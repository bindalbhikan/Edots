from collections import Counter

import pytest

from ultron.workings.rating_review import pipeline as rr

ROWS = [
    # Channel Name, Brand, MY SKU, MASTER SKU, MASTER STYLE CODE, STATUS, MYNTRA STYLE ID, AJIO JIOCODE, FLIPKART FSN
    ("MYNTRA", "Fashfun", "A-1", "A-1-S", "A-1", "ACTIVE", "111.0", None, None),
    ("MYNTRA PPMP", "Fashfun", "A-1", "A-1-M", "A-1", "ACTIVE", "111", None, None),
    ("MYNTRA FMCC", "Fashfun", "B-2", "A-1-S", "A-1", "PERMANENT INACTIVE", "111", None, None),
    ("MYNTRA DBCC", "Dressberry", "A-1", "A-1-S", "A-1", "ACTIVE", "222", None, None),
    ("MYNTRA", "Fashfun", "C-3", "C-3-S", "C-3", "PERMANENT INACTIVE", "333", None, None),
    ("AJIO API", "Fashfun", "A-1", "A-1-S", "A-1", "ACTIVE", None, "999_red", None),
    ("FLIPKART", "Serein", "A-1", "A-1-S", "A-1", None, None, None, "FSNONE"),
    ("MEESHO", None, "A-1", "A-1-S", "A-1", "ACTIVE", None, None, None),
]


def test_one_row_per_style_every_account_together():
    st = rr.styles_of(ROWS)
    assert {p: len(v) for p, v in st.items()} == {"MYNTRA": 3, "AJIO": 1, "FLIPKART": 1}
    one = next(r for r in st["MYNTRA"] if r["code"] == "111")
    assert one["skus"] == {"A-1-S", "A-1-M"} and one["my_sku"] == "A-1" and one["my_skus"] == 2
    assert one["brand"] == "Fashfun" and one["status"] == "ACTIVE" and one["shared"] == 1   # A-1-S is on 222 too
    assert next(r for r in st["MYNTRA"] if r["code"] == "333")["shared"] == 0


def test_missing_values_stay_blank_never_zero():
    st = rr.styles_of(ROWS)
    ratings = {"MYNTRA": {"111": {"ratings": 40, "reviews": 7, "average": 4.26}}, "AJIO": {}, "FLIPKART": {}}
    sold = Counter({("MYNTRA", "A-1-S"): 3, ("MYNTRA", "A-1-M"): 1})
    sheets = rr.build(st, ratings, sold, Counter({"A-1-S": 5}), {}, {"MYNTRA": True})
    assert sheets["MYNTRA"][0] == rr.HEADERS and "ACCOUNT" not in rr.HEADERS
    by = {row[4]: row for row in sheets["MYNTRA"][1]}
    assert by["111"][1:3] == ["Fashfun", "A-1"] and by["111"][5:10] == [4.3, 7, 40, 4, 5]
    assert "2 MY SKUs" in by["111"][11]
    assert by["222"][5:8] == [None, None, None] and by["222"][8:10] == [3, 5]
    assert sheets["FLIPKART"][1][0][5:8] == [None, None, None]
    sheets = rr.build(st, ratings, None, None, {}, {"MYNTRA": True})       # sale and stock not read: blank, not 0
    assert sheets["AJIO"][1][0][8:10] == [None, None]


def test_pick_prefers_active_then_most_frequent():
    assert rr.pick([("B", "PERMANENT INACTIVE"), ("B", ""), ("A", "ACTIVE")]) == "A"
    assert rr.pick([("B", ""), ("A", ""), ("B", "")]) == "B"
    assert rr.pick([("", "ACTIVE")]) == ""


def test_channels():
    assert rr.portal_of_channel("Bindal - Myntra Dressberry CC") == "MYNTRA"
    assert rr.portal_of_channel("Bindal - Myntra PPMP") == "MYNTRA"
    assert rr.portal_of_channel("Bindal - AJIO") == "AJIO"
    assert rr.portal_of_channel("Bindal - Flipkart") == "FLIPKART"
    assert rr.portal_of_channel("Bindal - Meesho") is None


def test_ajio_page():
    page = '"numUserRatings":"57","averageRating":"4.1","textReview":{"pageNumber":0,"pageSize":10,"totalReviews":9}'
    assert rr.ajio_parse(200, page) == {"ratings": 57, "average": 4.1, "reviews": 9}
    assert rr.ajio_parse(200, '"baseOptions": []') == {"ratings": None, "average": None, "reviews": None}
    assert rr.ajio_parse(404, "") is None
    with pytest.raises(RuntimeError):
        rr.ajio_parse(403, "Access Denied")


def test_myntra_style_ratings_reads_past_a_page_of_repeats():
    from ultron.workings.portals.myntra import MyntraPortal

    styles = [{"styleId": i, "styleLifetimeTotalRatings": i, "styleLifetimeTotalReviews": 1,
               "styleLifetimeAvgRating": 4.0} for i in range(1, 251)]

    class Fake(MyntraPortal):
        def __init__(self):
            pass

        def _call(self, method, path, *, safe=None, **kw):
            body = kw["json"]
            n, size = body["pageNo"], body["pageSize"]
            if n == 1 and body.get("sortBy") == "styleId":   # one order repeats page 0 as page 1
                n = 0
            return {"status": {"totalCount": len(styles)}, "data": styles[n * size:(n + 1) * size]}

    got, total = Fake().style_ratings()
    assert total == 250 and len(got) == 250 and got["7"]["ratings"] == 7
