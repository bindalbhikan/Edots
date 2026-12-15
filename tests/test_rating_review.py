from collections import Counter

import pytest

from ultron.workings.rating_review import pipeline as rr

ROWS = [
    # Channel Name, MY SKU, MASTER SKU, MASTER STYLE CODE, STATUS, MYNTRA STYLE ID, AJIO JIOCODE, FLIPKART FSN
    ("MYNTRA", "A-1", "A-1-S", "A-1", "ACTIVE", "111.0", None, None),
    ("MYNTRA PPMP", "A-1", "A-1-M", "A-1", "ACTIVE", "111", None, None),
    ("MYNTRA DBCC", "A-1", "A-1-S", "A-1", "ACTIVE", "222", None, None),
    ("MYNTRA", "A-1", "A-1-S", "A-1", "PERMANENT INACTIVE", "333", None, None),
    ("AJIO API", "A-1", "A-1-S", "A-1", "ACTIVE", None, "999_red", None),
    ("FLIPKART", "A-1", "A-1-S", "A-1", None, None, None, "FSNONE"),
    ("MEESHO", "A-1", "A-1-S", "A-1", "ACTIVE", None, None, None),
]


def test_styles_one_row_per_code_and_account():
    st = rr.styles_of(ROWS)
    assert {p: len(v) for p, v in st.items()} == {"MYNTRA": 3, "AJIO": 1, "FLIPKART": 1}
    main = next(r for r in st["MYNTRA"] if r["code"] == "111")
    assert main["account"] == "MAIN" and main["skus"] == {"A-1-S", "A-1-M"} and main["shared"] == 1
    old = next(r for r in st["MYNTRA"] if r["code"] == "333")
    assert old["status"] == "PERMANENT INACTIVE" and old["shared"] == 1   # A-1-S is on 111 too
    assert next(r for r in st["MYNTRA"] if r["code"] == "222")["shared"] == 0   # another account


def test_missing_values_stay_blank_never_zero():
    st = rr.styles_of(ROWS)
    ratings = {"MYNTRA": {"111": {"ratings": 40, "reviews": 7, "average": 4.26}}, "AJIO": {}, "FLIPKART": {}}
    sold = Counter({("MYNTRA", "MAIN", "A-1-S"): 3, ("MYNTRA", "MAIN", "A-1-M"): 1, ("MYNTRA", "DBCC", "A-1-S"): 2})
    sheets = rr.build(st, ratings, sold, Counter({"A-1-S": 5}), {}, {"MYNTRA": True})
    by = {row[4]: row for row in sheets["MYNTRA"][1]}
    assert by["111"][5:10] == [4.3, 7, 40, 4, 5]
    assert by["222"][5:8] == [None, None, None] and by["222"][8:10] == [2, 5]
    assert by["333"][8:10] == [3, 5] and "shared with 1 other" in by["333"][11]
    fk = sheets["FLIPKART"][1][0]
    assert fk[5:8] == [None, None, None]
    # sale and stock not read: blank, not 0
    sheets = rr.build(st, ratings, None, None, {}, {"MYNTRA": True})
    assert sheets["AJIO"][1][0][8:10] == [None, None]


def test_channels():
    assert rr.portal_of_channel("Bindal - Myntra Dressberry CC") == ("MYNTRA", "DBCC")
    assert rr.portal_of_channel("Bindal - Myntra Fashfun Murcia CC") == ("MYNTRA", "FMCC")
    assert rr.portal_of_channel("Bindal - Myntra PPMP") == ("MYNTRA", "MAIN")
    assert rr.portal_of_channel("Bindal - AJIO") == ("AJIO", "")
    assert rr.portal_of_channel("Bindal - Flipkart") == ("FLIPKART", "")
    assert rr.portal_of_channel("Bindal - Meesho") is None


def test_ajio_page():
    page = '"numUserRatings":"57","averageRating":"4.1","textReview":{"pageNumber":0,"pageSize":10,"totalReviews":9}'
    assert rr.ajio_parse(200, page) == {"ratings": 57, "average": 4.1, "reviews": 9}
    assert rr.ajio_parse(200, '"baseOptions": []') == {"ratings": None, "average": None, "reviews": None}
    assert rr.ajio_parse(404, "") is None
    with pytest.raises(RuntimeError):
        rr.ajio_parse(403, "Access Denied")
