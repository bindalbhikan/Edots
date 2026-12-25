"""AJIO SPF: a return with Return QTY 0 was called off, so no parcel exists (25 Dec 2026: 6 of them stood as ELIGIBLE)."""
from datetime import date

from edots.workings.ajio_spf import claims
from edots.workings.ajio_spf import master_engine as e

TODAY = date(2026, 12, 25)


def _row(qty, **more):
    return {"RETURN ORDER NUMBER": "RT1", "Return Created Date": date(2026, 10, 11), "Return QTY": qty, "G4 PAYMENT": 417.63, **more}


def test_a_return_of_no_piece_is_never_claimed_in_transit():
    rules = claims.Rules()
    assert claims.decide(_row(0), TODAY, rules) is None and claims.decide(_row("0"), TODAY, rules) is None
    assert claims.decide(_row(1), TODAY, rules)                       # paid, yet still claimed (owner, 24 Nov 2026)
    assert claims.decide(_row(""), TODAY, rules)                      # not known is not 0
    delivered = _row(0, **{"Return Delivered Date": date(2026, 12, 1)})
    assert claims.decide(delivered, TODAY, rules)[0] == claims.DISPUTE   # AJIO says it handed a parcel over
    assert claims.where({**_row(0), "G4 PAYMENT": 0}) == claims.CALLED_OFF
    for proof in ({"Return Status": "RETURN_CREATED"}, {"Delivery Challan No": "DC1"}, {"IC REVERSE": -417.63}):
        real = _row(0, **proof)                                       # quantity 0, yet AJIO treats it as a return
        assert claims.decide(real, TODAY, rules) and claims.where({**real, "G4 PAYMENT": 0}) == claims.ON_WAY
    soon = {**_row(0), "Return Created Date": date(2026, 10, 28)}
    assert claims.upcoming([soon], TODAY, rules)["transit"] == 0
    assert claims.upcoming([{**soon, "Return QTY": 1}], TODAY, rules)["transit"] == 1


def test_the_master_says_the_same():
    status = lambda qty: e.computed_values(_row(qty).get, TODAY)["CLAIM STATUS"]  # noqa: E731
    assert [status(q) for q in (0, "0", 1, "", None)] == ["NON ELIGIBLE", "NON ELIGIBLE", "ELIGIBLE", "ELIGIBLE", "ELIGIBLE"]
    for proof in ({"Return Status": "RETURN_CREATED"}, {"Delivery Challan No": "DC1"}, {"IC REVERSE": -417.63}):
        assert e.computed_values(_row(0, **proof).get, TODAY)["CLAIM STATUS"] == "ELIGIBLE"
