"""Portal sale: a Myntra order that came back as RTO is an RTO even when its status is F (business report's rule,
owner 17 Nov 2026: Myntra marks a returned RTO order cancelled)."""
import polars as pl

from ultron.workings.portal_sale import numbers


def test_myntra_rto_with_status_f_is_a_return_not_a_cancel():
    df = pl.DataFrame({"created on": ["2026-11-02 10:00:00"] * 4, "po_type": ["PPMP"] * 4,
                       "order status": ["F", "F", "C", "RTO"],
                       "rto creation date": ["2026-11-10", None, None, None],
                       "return creation date": [None, None, "2026-11-12", None]})
    got = numbers.myntra_orders(df)
    from datetime import date
    key = (date(2026, 11, 2), "MYNTRA")
    assert (got["GROSS"][key], got["RETURN"][key], got["CANCEL"][key]) == (4, 3, 1)
