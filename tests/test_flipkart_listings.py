"""Flipkart's listing table gives no row past 10,000: a bigger state is read by category, then brand (3 Dec 2026)."""
import pytest

from edots.workings.portals.flipkart import FlipkartClient, FlipkartError


def _client(items, limit, verticals):
    c = FlipkartClient.__new__(FlipkartClient)
    c.LIST_MAX = limit

    def post(path, body):
        if path.endswith("listingsFilterValues"):
            if body["requested_filter"] == "brand":
                return {"search_filter_value": {"brand": sorted({x["brand"] for x in items})}}
            return {"search_filter_value": {"vertical": {"tree": {"Clothing": {"vertical_group": {
                "Topwear": [{"id": v, "display_name": v.title()} for v in verticals]}}}}}}
        f, p = body["search_filters"], body["column"]["pagination"]
        hit = [x for x in items if all(x[k] in f[k] for k in ("vertical", "brand") if k in f)]
        start = p["batch_no"] * p["batch_size"]
        assert start < limit, "asked past the limit"
        return {"count": len(hit), "listing_data_response": hit[start:start + p["batch_size"]]}

    c._post = post
    return c


ITEMS = [{"listing_id": f"L{i}", "vertical": "top" if i < 12 else "dress", "brand": "A" if i % 2 else "B"} for i in range(15)]


def test_a_big_state_is_read_in_parts():
    got = _client(ITEMS, 8, ["top", "dress"]).listings("ARCHIVED", page_size=2)
    assert {x["listing_id"] for x in got} == {x["listing_id"] for x in ITEMS} and len(got) == 15


def test_a_listing_without_a_category_comes_by_brand():
    items = [*ITEMS, {"listing_id": "X", "vertical": "unlisted", "brand": "A"}]
    assert len(_client(items, 9, ["top", "dress"]).listings("ARCHIVED", page_size=3)) == 16


def test_a_part_missing_is_never_taken_as_complete():
    c = _client([*ITEMS, {"listing_id": "X", "vertical": "unlisted", "brand": ""}], 9, ["top", "dress"])
    post = c._post
    c._post = lambda path, body: ({"search_filter_value": {"brand": ["A", "B"]}} if body.get("requested_filter") == "brand"
                                  else post(path, body))
    with pytest.raises(FlipkartError):
        c.listings("ARCHIVED", page_size=3)
    assert len(c.listings("ARCHIVED", page_size=3, complete=False)) == 15 and c.last_count == 16
