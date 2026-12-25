"""AJIO master, 25 Dec 2026: a return carried the whole G4 of its invoice, the sale of the items the customer kept too, and SUMMARY's
SPF PAID AMT added every return's sale paid less taken back, not the claims."""
from openpyxl import Workbook

from edots.workings.ajio_spf import claims
from edots.workings.ajio_spf import master_engine as e


def test_a_return_gets_only_its_own_item_of_the_invoice():
    assert e.own_payment(799.2, 400, 400) == 399.6              # two items in one G4, one returned
    assert e.own_payment(799.2, 400, 800) == 399.6              # two pieces of a SKU on one invoice line: the credit note's value
    assert e.own_payment(399.62, 400, 400) == 399.62            # an invoice of one item: the ledger's own paisa
    assert e.own_payment(799.2, None, 800) == 799.2
    assert e.own_payment(500, None, None) == 500                # value not known: left as the ledger says


def test_the_summary_counts_real_tickets_and_only_what_ajio_left_with_us():
    headers = [e.SUMMARY_ACCOUNT_HEADER, "RETURN MONTH", "FINAL RETURN STATUS", "CLAIM STATUS", "CLAIM TYPE", "TICKET ID", e.SUMMARY_AMOUNT_HEADER,
               "G4 PAYMENT", "IC REVERSE"]
    index = {h: i for i, h in enumerate(headers)}
    of = lambda final, ticket, paid, back: (["P1", None, None, None, None, ticket, 400.0, paid, back],  # noqa: E731
                                            {"RETURN MONTH": "2026-10", "FINAL RETURN STATUS": final})
    records, worked = zip(of(e.PAYMENT_DONE, "123", 399.6, None),                               # a claim: paid, never taken back
                          of(e.PAYMENT_DONE, "Unable To Raise Ticket", 399.6, None),            # no claim was made
                          of(e.PAYMENT_DONE, None, 399.6, None), of("", "124", 399.6, 400.0),   # taken back: the ticket is not paid
                          of(e.RECEIVED, "125", 399.6, None), of("", "#N/A", None, 400.0))
    wb = Workbook()
    _, values = e.write_summary(wb, index, records, index, worked)
    ws = wb[e.SUMMARY_SHEET]
    at = {c.value: c.column_letter for c in ws[1]}
    row = next(r for r in range(2, ws.max_row + 1) if ws.cell(r, 2).value == "2026-10")
    assert {k: values[f"{at[k]}{row}"] for k in ("TOTAL RETURNS", "PAYMENT DONE", "CLAIM DONE", "SPF PAID AMT")} == {
        "TOTAL RETURNS": 6, "PAYMENT DONE": 3, "CLAIM DONE": 3, "SPF PAID AMT": 399.6}
    assert '"<>Unable To Raise Ticket"' in ws[f"{at['CLAIM DONE']}{row}"].value


def test_unable_to_raise_is_no_ticket_but_nothing_to_raise_again():
    row = {"TICKET ID": "Unable To Raise Ticket"}
    assert claims.has_ticket(row) and not claims.ticket_raised(row)
    assert claims.ticket_raised({"TICKET ID": "123"}) and not claims.ticket_raised({"TICKET ID": "#N/A"})
