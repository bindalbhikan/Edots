"""Myntra calculator: the port of the owner's Chrome scanner writes what the scanner wrote; V2's own code reads it."""
import sys
from datetime import datetime, timezone
from pathlib import Path

from edots.workings.myntra_calc import pipeline as P
from edots.workings.myntra_calc import scan as S


def test_js_numbers_and_title():
    assert [S.js(35.0), S.js(3.3898), S.js(1.18), S.js(0), S.js(None), S.js(502)] == ["35", "3.3898", "1.18", "0", "", "502"]
    assert S.title("WOMEN") == "Women" and S.title("all about you") == "All About You" and S.title(None) == ""
    assert S.iso(datetime(2026, 10, 21, 9, 45, 28, 636000, tzinfo=timezone.utc)) == "2026-10-21T09:45:28.636Z"


def test_segments_as_the_scanner():
    # fee 29.5 up to Sell Price excl GT 250, then 35.4; one GT band
    pts = [{"sp": sp, "ex": sp - 37, "gt": 37, "f": 29.5 if sp - 37 <= 250 else 35.4} for sp in range(100, 2501, 1)]
    assert S.segments(pts, lambda p: p["f"]) == "0:29.5,251:35.4"


def test_anchor_lines(monkeypatch):
    # the anchor is the listing's anchorSettlement, not the recommended settlement; a bag recommendation without one
    # is no anchor (the portal gives it the incentive rates at every price)
    recs = [{"sourceType": "INCENTIVE", "styleId": 19678618, "recommendedSettlementAmount": 480.0, "optInStatus": True,
             "updatedOn": "2026-10-20T18:10:12.000+05:30", "styleMeta": {"brandName": "Fashfun"},
             "currentListingPriceBreakdown": {"tolerance": 0.5, "anchorSettlement": 502.0}},
            {"sourceType": "INCENTIVE", "styleId": 19678618, "recommendedSettlementAmount": 400, "optInStatus": False,
             "updatedOn": "2026-10-01T00:00:00.000+05:30", "styleMeta": {"brandName": "Fashfun"},
             "currentListingPriceBreakdown": {"anchorSettlement": 400}},
            {"sourceType": "INCENTIVE", "styleId": 48506125, "recommendedSettlementAmount": 391.53, "bagConfigId": 824613,
             "optInStatus": True, "styleMeta": {"brandName": "Chemistry"},
             "currentListingPriceBreakdown": {"tolerance": 0.5, "anchorSettlement": None}}]
    text = S.anchors_text(None, recs, "19170", datetime(2026, 10, 21, tzinfo=timezone.utc))
    lines = text.splitlines()
    assert len(lines) == 2
    assert lines[0].startswith("# seller=19170 fetched=2026-10-21T00:00:00.000Z source=fetchRecommendationsFilter records=3 "
                               "anchors=1 tp_records=0 tp_commission_pct=0 tp_fixed_fee=3 tp_probe_style=default")
    assert lines[1] == ("type=incentive|style=19678618|brand=Fashfun|settlement=502|tolerance=0.5|optin=1|"
                        "updated=2026-10-20T18:10:12.000+05:30")
    # V2's own reader takes it
    sys.path.insert(0, str(P.V2))
    import myntra_common
    path = Path(__file__).parent / "_anchors.txt"
    try:
        path.write_text(text, encoding="utf-8")
        meta, inc, tp = myntra_common.read_anchors(str(path))
    finally:
        path.unlink()
    assert meta["seller"] == "19170" and inc[0]["settlement"] == 502.0 and inc[0]["optin"] and tp == []


def test_v2_config_names():
    assert P.calc_name(19170) == "MAIN SELLER ID 19170.xlsx" and P.gt_name(32207) == "GT_Report_32207.xlsx"


def test_history_keeps_one_row_with_first_and_last_seen():
    from datetime import date

    from edots.workings.myntra_calc import history as H
    months = {}
    for d in (date(2026, 12, 8), date(2026, 12, 9)):
        H.add(months, d, H.from_pdf("Rate card A.pdf", d))
    df = months["MYNTRA RATE HISTORY DEC-26.xlsx"]["RATE CARD PDFS"]
    assert df.rows() == [("Rate card A.pdf", "2026-12-08", "2026-12-09")]
    assert H.file_name(date(2026, 1, 3)) == "MYNTRA RATE HISTORY JAN-26.xlsx"


def test_every_row_has_its_own_array_formula(tmp_path):
    """22 Dec 2026: added rows shared the copied row's array formula, so Excel repaired MAIN's calculator."""
    from openpyxl import Workbook, load_workbook
    from openpyxl.worksheet.formula import ArrayFormula
    from openpyxl.worksheet.table import Table

    from edots.workings.myntra_calc.pipeline import sync_rows
    wb = Workbook()
    ws = wb.active
    ws.title = "TP TO SP"
    ws.append(["Style id", "Brand", "Category", "Gender", "SKU", "TP", "Return %", "SP"])
    for r in (2, 3):
        ws.append([r, "B", "Tops", "Women", "S", 100, 0.3, None])
        ws.cell(r, 8).value = ArrayFormula("H2", f"=SUM(F{r}*2)")        # row 3 has the old fault
    ws.add_table(Table(displayName="T", ref="A1:H3"))
    path = tmp_path / "c.xlsx"
    wb.save(path)
    assert sync_rows(path, [(4, "B", "Tops"), (5, "B", "Tops")], {}, lambda sid, sku: ("S", 100))["new"] == 2
    ws = load_workbook(path)["TP TO SP"]
    assert [(ws.cell(r, 8).value.ref, ws.cell(r, 8).value.text) for r in range(2, 6)] == [
        (f"H{r}", f"=SUM(F{r}*2)") for r in range(2, 6)]


def split(sell, **more):
    lost = sum(v for k, v in more.items() if not k.startswith("max"))
    return {"sellingPriceExcludeGtaFees": sell, "commissionAmount": 10.0, "fixedFee": 20.0, "maxCollectionCostAmount": 9.9,
            "settlementAmount": round(sell - 30 - lost, 2), **more}


def test_a_new_charge_is_named_by_its_field_and_a_nameless_one_is_still_priced():
    """Owner, 22 Dec 2026: a charge Myntra adds later becomes a column by itself."""
    assert S.extra_charges(split(500)) == {}
    assert S.extra_charges(split(500, collectionCostAmount=11.8)) == {"Collection Cost": 11.8}
    assert S.extra_charges(split(500, collectionCostAmount=11.8, returnShieldFee=7.0)) == {
        "Collection Cost": 11.8, "Return Shield Fee": 7.0}
    nameless = {**split(500), "settlementAmount": 465.0}
    assert S.extra_charges(nameless) == {"Other Charge": 5.0}
    assert S.extra_charges({**split(500, collectionCostAmount=11.8), "tolerance": 4, "newInfoAmount": 3.0}) == {"Collection Cost": 11.8}


def test_charges_are_read_per_style_and_a_refusal_is_not_zero(tmp_path):
    from edots.workings.portals.myntra_pricing import Refused

    class Portal:
        def style(self, sid):
            return {"brand": "B"}

        def settlement_at(self, view, price, sid):
            if sid == 3:
                raise Refused("no")
            more = {1: {"collectionCostAmount": round(price * .0236, 2)},
                    4: {"collectionCostAmount": round(price * .0236, 2), "packFee": round(5 + price * .01, 2)},
                    5: {"stepFee": 5.0 if price < 1000 else 50.0}}.get(sid, {})
            return split(price, **more)
    rows = [(i, "B", "Tops") for i in (1, 2, 3, 4, 5, 1)]
    got = S.charges(Portal(), rows, {}, "19170", tmp_path)
    assert sorted(got["unread"]) == [3, 5] and got["found"] == {"Collection Cost": 2, "Pack Fee": 1}
    assert next(tmp_path.glob("portal_charges_*.txt")).read_text().splitlines()[1:] == [
        "1|Collection Cost|0.0236|0", "2", "4|Collection Cost|0.0236|0", "4|Pack Fee|0.01|5"]


def test_settlement_and_list_price_take_the_charges():
    """The portal's own answers of 22 Dec 2026: style 49210396, 2.36 %, level 1, commission 1 %, fee Rs 32."""
    sys.path.insert(0, str(Path(P.__file__).parent / "v2"))
    from myntra_common import CalcModel
    m = CalcModel.__new__(CalcModel)
    m.gst, m.mode, m.gt_thr, m.slot_thr = 1.18, "Standard", [500], [450]
    key = ("B", "Shirts")
    m.gt, m.com, m.ff, m.icom, m.iff = {key: [0] * 5 + [39]}, {key: [0] * 5 + [0.01]}, {key: [0] * 5 + [32]}, {}, {}
    assert round(m.settlement(key, 484, extra=(0.0236, 0)), 2) == 391.49
    assert round(m.settlement(key, 484), 2) == 401.99
    assert round(m.settlement(key, 484, extra=(0.0236, 5)), 2) == 386.49
    assert round(m.list_price_for(key, 386.487, extra=(0.0236, 5))) == 484


def test_the_incentive_limit_is_measured_on_the_portal():
    """35089215, 22 Dec 2026: the incentive is gone at 934 although the recommendation gave 935.65."""
    slabs = {"G": "0:39,500:65,750:100,1150:230", "I": "0:0,451:20,701:10,1051:0", "J": "0:0"}
    prices = S.incentive_prices(slabs)
    assert 934 in prices and 1300 not in prices and prices[-1] == 1278      # sell 1048 under GT 230

    def quote(sp):
        return {"incentiveFixedCost": 10 if sp <= 931 else 0}
    assert S.incentive_limit(quote(prices[-1]), prices, quote) == 931.99
    assert S.incentive_limit({"incentiveFixedCost": 10}, prices, quote) == S.NO_LIMIT
    assert S.incentive_limit({}, prices, lambda sp: {}) == 1
    assert S.incentive_limit({}, [], quote) is None and S.incentive_prices(None) == []


def test_a_category_without_an_answer_is_read_with_another_style(tmp_path, monkeypatch):
    """22 Dec 2026: DressBerry Shirts had no answer and was priced with GT 0."""
    good = {"C": "0:1", "F": "0:1", "I": "0:0", "J": "0:0", "G": "0:39", "calls": 1, "check": None}

    def answer(self, r):
        if r["styleId"] == 7:
            raise ConnectionError("no data")
        return good

    def look_up(pricing, rows, errors):
        for r in rows:
            r.update(view={"gender": "WOMEN"}, status="OK")
    monkeypatch.setattr(S, "RETRY_WAIT", 0)
    monkeypatch.setattr(S, "look_up", look_up)
    monkeypatch.setattr(S, "_post", lambda pricing, url, body: {"gender": "WOMEN"})
    monkeypatch.setattr(S, "anchors_text", lambda *a: "")
    monkeypatch.setattr(S.Scan, "scan", answer)
    rows = [{"brand": "B", "category": "Shirts", "styleId": 7}]
    got = S.portal_data(None, "1", [dict(rows[0])], [], tmp_path, others={("B", "Shirts"): [7, 8]})
    assert got["errors"] == [] and got["slabs"][("B", "Shirts")] == good
    got = S.portal_data(None, "1", [dict(rows[0])], [], tmp_path)
    assert len(got["errors"]) == 1 and "status=ERROR" in next(tmp_path.glob("portal_slabs*")).read_text()
