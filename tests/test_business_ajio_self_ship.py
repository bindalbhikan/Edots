"""A self-shipped customer return must not remain Delivered in business reporting."""
import polars as pl

from edots.workings.business_report import ajio


def test_self_ship_without_shipping_charge_respects_quantity_and_return_window():
    orders = pl.DataFrame({
        "Cust Order No": ["A", "B", "C", "D"],
        "Seller SKU": ["TEST-SKU"] * 4,
        "Cust Order Date": ["Thu Oct 01 10:00:00 IST 2026"] * 4,
        "Status": ["Delivered"] * 4,
        "Order Qty": ["1"] * 4,
        "Selling Price": ["100"] * 4,
    })
    rtv = pl.DataFrame({
        "Cust Order No": ["A", "B", "C", "D"],
        "SELLER SKU": ["TEST-SKU"] * 4,
        "Return Type": ["SELF_SHIP_WITHOUT_SHIPPING_CHARGE"] * 3 + ["RTO"],
        "Return QTY": ["1", "0", "1", "1"],
        "Return Created Date": ["Sat Nov 14 23:59:59 IST 2026"] * 2
        + ["Sun Nov 15 00:00:00 IST 2026", "Sat Nov 14 10:00:00 IST 2026"],
        "Cust Return Reason": ["Test reason"] * 4,
        "RETURN ORDER NUMBER": ["RA", "RB", "RC", "RD"],
        "Return Status": ["RETURN_DELIVERED"] * 4,
        "Credit Note Number": ["CA", "CB", "CC", "CD"],
    })
    master = pl.DataFrame(schema={c: pl.Utf8 for c in (
        "Channel Name", "Channel Listing SKU Code", "MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "Brand"
    )})
    raw = ajio.raw_data(orders, rtv, None, master)
    statuses = dict(zip(raw["CUST ORDER NO"], raw["FINAL STATUS"]))
    assert statuses == {"A": "Customer Return", "B": "Delivered", "C": "Delivered", "D": "RTO"}
    assert raw["QTY"].sum() == 4
    assert raw["SALE VALUE"].sum() == 400
    assert ajio.returned_units(raw, rtv).to_list() == [1, 0, 0, 1]


def test_a_return_called_off_since_is_no_return():
    """The month's saved file still says Return QTY 1, a newer one 0 with no status: the customer kept the piece. A 0 with a status did come back."""
    orders = pl.DataFrame({"Cust Order No": ["A", "B"], "Seller SKU": ["S"] * 2, "Cust Order Date": ["Thu Oct 01 10:00:00 IST 2026"] * 2,
                           "Status": ["Delivered"] * 2, "Order Qty": ["1"] * 2, "Selling Price": ["100"] * 2})
    rtv = pl.DataFrame({"Cust Order No": ["A", "B"] * 2, "SELLER SKU": ["S"] * 4, "Return Type": ["REPL"] * 4, "Return QTY": ["1", "1", "0", "0"],
                        "Return Created Date": ["Tue Oct 06 10:00:00 IST 2026"] * 4, "Cust Return Reason": ["Size"] * 4,
                        "RETURN ORDER NUMBER": ["RA", "RB"] * 2, "Return Status": [None, None, None, "RETURN_DELIVERED"], "Credit Note Number": [None] * 4},
                       schema_overrides={"Credit Note Number": pl.Utf8})
    master = pl.DataFrame(schema={c: pl.Utf8 for c in (
        "Channel Name", "Channel Listing SKU Code", "MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "Brand")})
    raw = ajio.raw_data(orders, rtv, None, master)
    assert dict(zip(raw["CUST ORDER NO"], raw["FINAL STATUS"])) == {"A": "Delivered", "B": "Customer Return"}
    assert ajio.returned_units(raw, rtv).to_list() == [0, 1]
