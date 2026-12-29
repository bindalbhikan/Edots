"""AJIO SPF: a return with Return QTY 0 was called off, so no parcel exists (25 Dec 2026: 6 of them stood as ELIGIBLE)."""
from datetime import date, timedelta

from openpyxl import Workbook, load_workbook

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


def test_a_return_whose_pickup_was_cancelled_or_that_never_left_is_not_on_its_way():
    kind = lambda **row: e.computed_values(_row(row.pop("qty", 1), **row).get, TODAY)["CLAIM TYPE"]  # noqa: E731
    assert kind(**{"COURIER PICKUP": "PICKUP CANCELLED"}) == kind(qty=0) == "RETURN CANCELLED" and kind() == "RETURN IN TRANSIT"
    took = {"COURIER PICKUP": "PICKUP CANCELLED", "3PL Delivery Status": "Pickup Cancelled", "IC REVERSE": 417.63}
    assert kind(**took) == "RETURN IN TRANSIT" and kind(**{**took, "IC REVERSE": 0}) == "RETURN CANCELLED"        # taken back: a new pickup follows
    back = {"Return Delivered Date": date(2026, 12, 1)}
    assert kind(**back) == kind(**back, **{"COURIER PICKUP": "PICKUP CANCELLED"}) == "RETURN NOT RECEIVED"       # AJIO took the money: it is owed
    never = {"Return Type": "RTO", "COURIER PICKUP": "NOT PICKED UP"}
    assert kind(**never) == kind(**never, **back) == "RETURN CANCELLED"
    assert kind(**{**never, "Return Type": "RVP"}) == "RETURN IN TRANSIT"                                        # still at the customer's
    column = {h: i for i, h in enumerate(["RETURN ORDER NUMBER", "Return Created Date", "Return Status", "3PL Delivery Status", "Return Delivered Date",
                                          "Delivery Challan Date", "Delivery Challan No", "Return QTY", "Return Type", "OMSGURU STATUS", "MANUAL RETURN STATUS",
                                          "G4 PAYMENT", "IC REVERSE", "COURIER PICKUP", "AGE (DAYS)", "FINAL RETURN STATUS"])}
    formula = e.computed_formulas(column, 5)["CLAIM TYPE"]
    assert 'IF(AND(I5="RTO",N5="NOT PICKED UP"),"RETURN CANCELLED"' in formula and 'N5="PICKUP CANCELLED"' in formula
    assert 'AND(OR(ISNUMBER(SEARCH("CANCEL",D5)),N5="PICKUP CANCELLED"),NOT(IFERROR(N(M5)<>0,FALSE)))' in formula
    assert formula.count("(") == formula.count(")")


def test_the_saved_values_follow_what_is_written_later(tmp_path):
    """A pickup or a ticket written after the master was built changes CLAIM STATUS and the SUMMARY: the saved values too."""
    head = ["POB ID", "RETURN ORDER NUMBER", "Return Created Date", "Return Status", "3PL Delivery Status", "Return Delivered Date",
            "Delivery Challan Date", "Delivery Challan No", "Return QTY", "FWD B2B Invoice Amt", "OMSGURU STATUS", "MANUAL RETURN STATUS",
            "G4 PAYMENT", "IC REVERSE", "TICKET ID", "COURIER PICKUP", "RETURN MONTH", "AGE (DAYS)", "CLAIM STATUS", "CLAIM TYPE",
            "FINAL RETURN STATUS"]
    column = {h: i for i, h in enumerate(head)}
    made = date.today() - timedelta(days=70)
    rows = [["PO1", f"RT{n}", made, *[None] * 5, 1, 500, *[None] * 11] for n in (1, 2)]
    path = tmp_path / "m.xlsx"
    wb = Workbook()
    wb.active.title = e.SHEET
    wb.active.append(head)
    ws = wb.create_sheet(e.TRANSIT_SHEET)
    ws.append(head)
    for n, row in enumerate(rows, start=2):
        ws.append(row)
        for h, formula in e.computed_formulas(column, n).items():
            ws.cell(n, column[h] + 1, formula)
    worked = [e.computed_values(dict(zip(head, row)).get) for row in rows]
    _, totals = e.write_summary(wb, column, rows, column, worked)
    wb.save(path)
    e.store_values(path, {e.TRANSIT_SHEET: {f"S{n}": w["CLAIM STATUS"] for n, w in enumerate(worked, start=2)}, e.SUMMARY_SHEET: totals})

    def seen():
        book = load_workbook(path, data_only=True)
        total = {book[e.SUMMARY_SHEET].cell(1, c.column).value: c.value for c in book[e.SUMMARY_SHEET][book[e.SUMMARY_SHEET].max_row]}
        return [book[e.TRANSIT_SHEET][f"S{n}"].value for n in (2, 3)], total["ELIGIBLE CLAIMS"], total["CLAIM DONE"]

    assert seen() == (["ELIGIBLE", "ELIGIBLE"], 2, 0)
    book = load_workbook(path)
    book[e.TRANSIT_SHEET].cell(2, column["COURIER PICKUP"] + 1, "NOT PICKED UP")
    book[e.TRANSIT_SHEET].cell(3, column["TICKET ID"] + 1, "123")
    e.resave(book, path)
    assert seen() == (["NON ELIGIBLE", "ELIGIBLE"], 0, 1)
