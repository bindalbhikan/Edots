"""Myntra Ads report: the login paste, the API's number shapes, IST day bounds, style actions and the
style -> campaign reconciliation (a campaign whose styles do not add up is left out and named)."""
from datetime import date

from edots.workings.myntra_ads import pipeline as p
from edots.workings.portals import myntra_ads as ma


def test_parse_cookies_keeps_only_the_ads_login():
    devtools = "accept\n*/*\ncookie\n_d_id=x; erp.at=A1; at=buyer; erp.rt=R1; session=S0; session=S1; _xsrf=X\norigin\nh"
    assert ma.parse_cookies(devtools) == {"erp.at": "A1", "erp.rt": "R1", "session": "S1", "_xsrf": "X"}
    assert ma.parse_cookies('{"cookie": "erp.at=A; foo=b"}') == {"erp.at": "A"}
    assert ma.parse_cookies("curl 'u' -b 'session=S; x=y'") == {"session": "S"}


def test_numbers_and_days():
    assert ma.num("91027") == 91027 and ma.num(None) == 0 and ma.num({"direct": 1, "total": 3.5}) == 3.5
    start, end = ma.ms(date(2026, 12, 8)), ma.ms(date(2026, 12, 8), end=True)
    assert end - start == 86_400_000 - 1
    assert ma.day_of(start) == ma.day_of(end) == date(2026, 12, 8)


def test_actions():
    lim = (2.0, 6.0, 300.0)
    assert p.action(400, 0, 0, *lim) == "PAUSE: no sale"
    assert p.action(400, 500, 1, *lim) == "CHECK: low ROI"
    assert p.action(100, 900, 2, *lim) == "BOOST: high ROI"
    assert p.action(100, 0, 0, *lim) == ""          # too little spend to judge


def _metrics(spend, revenue=0.0, units=0):
    return {"budget_metrics": {"budget_spend": spend}, "performance_metrics": {"impressions": "100", "clicks": "10"},
            "revenue_metrics": {"revenue": {"total": revenue}, "units_sold": {"total": units}}}


class FakeAds:
    def __init__(self, style_spend):
        self.style_spend = style_spend

    def summary(self, acc, start, end):
        return {"detailed_summary": [{"date": str(ma.ms(date(2026, 12, 8))), "reporting_metrics": {
                    "total_budget_spend": 100, "total_revenue": 300, "units_sold": "2", "impressions": "100", "clicks": "10"}}],
                "last_updated_revenue_metrics": ma.ms(date(2026, 12, 9))}

    def report(self, acc, view, start, end, **f):
        if view == ma.VIEW_CAMPAIGN:
            return [{"campaign_id": "C1", "campaign_name": "Dresses", "campaign_status": "LIVE",
                     "campaign_metrics": _metrics(100, 300, 2)}]
        if view == ma.VIEW_ADGROUP:
            return [{"ad_group_id": "G1", "ad_group_name": "g", "campaign_metrics": _metrics(100, 300, 2)}]
        if view == ma.VIEW_STYLE:
            return [{"product_id": 111, "product_name": "Dress", "campaign_metrics": _metrics(self.style_spend, 300, 2)}]
        return []

    def wallet(self, acc):
        return {"ro_balance": 50, "fc_balance": 0}

    def action_cards(self, acc):
        return []


def test_collect_reconciles_styles_with_the_campaign():
    acc = ma.AdAccount("AA1", "BA1", "Brand account")
    checks: list[str] = []
    got = p.collect(FakeAds(100), acc, date(2026, 12, 8), checks)
    assert checks == [] and got["fresh"] and len(got["styles"]) == 1 and got["yday"]["spend"] == 100
    checks = []
    got = p.collect(FakeAds(60), acc, date(2026, 12, 8), checks)
    assert got["styles"] == [] and any("Dresses" in c and "left out" in c for c in checks)


def test_stale_revenue_is_named():
    class Stale(FakeAds):
        def summary(self, acc, start, end):
            d = super().summary(acc, start, end)
            d["last_updated_revenue_metrics"] = ma.ms(date(2026, 12, 8))   # 8 Dec 00:00: the day not complete
            return d
    checks: list[str] = []
    got = p.collect(Stale(100), ma.AdAccount("AA1", "BA1", "X"), date(2026, 12, 8), checks)
    assert not got["fresh"] and any("revenue" in c for c in checks)
