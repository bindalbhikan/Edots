"""Bank match (workings/bank_match): every payout a portal reports against the credits of the Tally bank file. Made-up figures."""
from datetime import date, datetime

import pytest
import xlsxwriter

from edots.workings.bank_match import bank, match, pipeline, payouts
from edots.workings.core.xlsx import write_sheets

LEDGER = "Example Bank A/c No 000111"
OCT, NOV = date(2026, 10, 1), date(2026, 11, 1)


def tally(path, vouchers, period="1-Oct-26 to 31-Oct-26", total=None, centre="Demo"):
    """A Tally bank ledger as exported in detail. vouchers: (day, number, debit, credit, [(ledger, "1,000.00 Cr")])."""
    wb = xlsxwriter.Workbook(str(path))
    ws, day = wb.add_worksheet("Sheet1"), wb.add_format({"num_format": "d-mmm-yy"})
    rows = [["Example Limited"], [f"Cost Centre: {centre}"], [f"Under Ledger: {LEDGER}"], [period],
            ["Date", "Particulars", "", "", "Vch Type", "Vch No.", "Debit", "Credit"]]
    for d, no, debit, credit, lines in vouchers:
        rows.append([d, "(as per details)", "", "", "Bank Rec" if debit else "Bank Pay", no, debit or "", credit or ""])
        rows += [["", name, "", "", "", "", amount, ""] for name, amount in lines]
    sums = total or (sum(v[2] for v in vouchers), sum(v[3] for v in vouchers))
    rows += [["Opening Balance :"], ["Current Total :", "", "", "", "", "", *sums], ["Closing Balance :", "", "", "", "", "", sums[0] - sums[1]]]
    for r, row in enumerate(rows):
        for c, v in enumerate(row):
            if isinstance(v, date):
                ws.write_datetime(r, c, datetime(v.year, v.month, v.day), day)
            elif v != "":
                ws.write(r, c, v)
    wb.close()
    return path


def receipt(day, no, party, *amounts):
    total = round(sum(amounts), 2)
    return (day, no, total, 0, [(party, f"{total:,.2f} Cr"), *[(LEDGER, f"{a:,.2f} Dr") for a in amounts]])


def pay(portal, day, amount, ref, account="", kind=""):
    return payouts.Payout(portal, account, kind, ref, day, amount)


def credits_of(f):
    return [(c.portal, c.day.day, c.amount) for c in f.credits]


def test_a_tally_file_gives_every_credit_of_a_portal_and_no_name_of_anyone_else(tmp_path):
    f = bank.read(tally(tmp_path / "OCT.xlsx", [
        receipt(date(2026, 10, 1), "1", "Myntra Designs Pvt Ltd", 100000.5, 250.25),
        # the bank side booked as one sum: the party's own lines are the single credits
        (date(2026, 10, 12), "2", 3000.0, 0, [("Myntra Designs Pvt Ltd", "1,000.00 Cr"), ("Myntra Designs Pvt Ltd", "2,000.00 Cr"), (LEDGER, "3,000.00 Dr")]),
        receipt(date(2026, 10, 13), "3", "Fashnear Technologies Pvt Ltd", 500.0),
        receipt(date(2026, 10, 14), "4", "Reliance Retail Limited ( AJIO ) Sale", 700.0),
        receipt(date(2026, 10, 15), "5", "Some Person", 42.0),
        (date(2026, 10, 16), "6", 0, 900.0, [("Another Person", "900.00 Dr"), (LEDGER, "900.00 Cr")]),
        (date(2026, 10, 17), "7", 0, 80.0, [("Myntra Designs Pvt Ltd", "80.00 Dr"), (LEDGER, "80.00 Cr")]),
    ]))
    assert (f.start, f.end) == (date(2026, 10, 1), date(2026, 10, 31))
    assert credits_of(f) == [("MYNTRA", 1, 100000.5), ("MYNTRA", 1, 250.25), ("MYNTRA", 12, 1000.0), ("MYNTRA", 12, 2000.0),
                             ("MEESHO", 13, 500.0), ("AJIO", 14, 700.0), ("", 15, 42.0)]
    assert [(c.portal, c.amount) for c in f.to_portals] == [("MYNTRA", 80.0)]
    assert "Person" not in repr(f)


def test_a_portal_receipt_with_a_deduction_counts_what_reached_the_bank(tmp_path):
    f = bank.read(tally(tmp_path / "OCT.xlsx", [(date(2026, 10, 1), "1", 95.0, 0, [
        ("Flipkart Internet Pvt Ltd", "100.00 Cr"), ("TDS Receivable", "5.00 Dr"), (LEDGER, "95.00 Dr")])]))
    assert credits_of(f) == [("FLIPKART", 1, 95.0)]


@pytest.mark.parametrize("change, says", [
    ({"total": (999.0, 0)}, "do not add up to Tally's Current Total"),
    ({"period": "October"}, "its heading has no period"),
])
def test_a_bank_file_that_is_not_whole_is_refused(tmp_path, change, says):
    path = tally(tmp_path / "OCT.xlsx", [receipt(date(2026, 10, 1), "1", "Myntra Designs Pvt Ltd", 100.0)], **change)
    with pytest.raises(ValueError, match=says):
        bank.read(path)


def test_the_same_book_exported_again_counts_once_and_another_cost_centre_is_added(tmp_path):
    old = bank.read(tally(tmp_path / "old.xlsx", [receipt(date(2026, 10, 1), "1", "Myntra Designs Pvt Ltd", 100.0),
                                                  receipt(date(2026, 10, 20), "2", "Myntra Designs Pvt Ltd", 200.0)]))
    new = bank.read(tally(tmp_path / "new.xlsx", [receipt(date(2026, 10, 1), "1", "Myntra Designs Pvt Ltd", 110.0)], period="1-Oct-26 to 15-Oct-26"))
    other = bank.read(tally(tmp_path / "other.xlsx", [receipt(date(2026, 10, 1), "9", "Myntra Designs Pvt Ltd", 7.0)], centre="Second"))
    credits, _ = bank.merge([new, other, old])
    assert sorted(c.amount for c in credits) == [7.0, 110.0, 200.0]


def run_match(ps, cs, periods=((OCT, date(2026, 10, 31)),), months=(date(2026, 9, 1), OCT)):
    whole = {(p, m) for p in payouts.PORTALS for m in months}
    return match.match(ps, [bank.Credit(p, d, "1", a) for p, d, a in cs], list(periods), whole)


def statuses(rows):
    return {(r.payout.ref if r.payout else r.credit.amount): r.status for r in rows}


def test_payouts_are_found_by_amount_and_day():
    rows = run_match(
        [pay("MYNTRA", date(2026, 10, 1), 100.0, "same day"), pay("MYNTRA", date(2026, 10, 9), 100.0, "after a weekend"),
         pay("MYNTRA", date(2026, 10, 5), 555.0, "never came"), pay("MYNTRA", date(2026, 10, 29), 60.0, "may come"),
         pay("FLIPKART", date(2026, 10, 7), 60000.71, "paise off"), pay("AJIO", date(2026, 10, 7), 555.0, "other portal")],
        [("MYNTRA", date(2026, 10, 1), 100.0), ("MYNTRA", date(2026, 10, 12), 100.0), ("FLIPKART", date(2026, 10, 7), 60001.00),
         ("AJIO", date(2026, 10, 7), 555.0), ("MYNTRA", date(2026, 10, 21), 2.75)])
    assert statuses(rows) == {"same day": match.IN_BANK, "after a weekend": match.IN_BANK, "never came": match.NOT_IN_BANK,
                              "may come": match.TOO_SOON, "paise off": match.IN_BANK, "other portal": match.IN_BANK, 2.75: match.NO_PAYOUT}


def test_a_small_payout_never_takes_a_credit_that_is_only_near_it():
    rows = run_match([pay("MYNTRA", date(2026, 10, 9), 2.35, "a")], [("MYNTRA", date(2026, 10, 9), 2.75)])
    assert statuses(rows) == {"a": match.NOT_IN_BANK, 2.75: match.NO_PAYOUT}


def test_one_bank_entry_for_a_whole_day_is_found():
    rows = run_match([pay("MYNTRA", date(2026, 10, 12), a, str(a)) for a in (10.0, 20.0, 30.5)], [("MYNTRA", date(2026, 10, 12), 60.5)])
    assert [(r.status, r.together) for r in rows] == [(match.IN_BANK, 3)] * 3


def test_a_credit_is_not_judged_without_the_payment_reports_it_could_be_in():
    late = [("MYNTRA", date(2026, 10, 3), 50.0)]            # it may belong to a payout of the last days of September
    assert statuses(run_match([], late, months=(OCT,))) == {50.0: match.NOT_CHECKED}
    assert statuses(run_match([pay("MYNTRA", date(2026, 9, 30), 50.0, "sep")], late)) == {"sep": match.IN_BANK}


def reports(tmp_path, months, partial=()):
    """The saved payment reports of made-up payouts: Myntra MAIN 1,000 + 200 on the 5th, Flipkart 300, AJIO 90 on the 6th."""
    found = {p: {date(2026, 9, 1): {}, **{m: {} for m in months}} for p in payouts.PORTALS}
    for m in months:
        tag, day = f"{m:%b-%y}".upper(), lambda n, m=m: m.replace(day=n)
        name = f"MYNTRA MAIN PAYMENT REPORT {tag}{' PARTIAL' if m in partial else ''}.csv"
        (tmp_path / name).write_text("paymentDate,paymentMethod,utrNumber,paymentAmount,Order_Type\n"
                                     f"{day(5)},prepaid,U1{tag},1000.0,Forward\n{day(5)},prepaid,U1{tag},1000.0,Forward\n{day(5)},postpaid,U2{tag},200.0,Forward\n", encoding="utf-8-sig")
        found["MYNTRA"][m][name] = tmp_path / name
        name = f"FLIPKART PAYMENT REPORT {tag}.xlsx"
        group = lambda h, rows: (["Payment Details"] + [""] * (len(h) - 1), [h, *rows])     # noqa: E731
        write_sheets(tmp_path / name, {
            "Summary of report": (["Settlement Report Summary", "", "", "x"], [["Line Item", "L1", "L2", "Amount Settled (Rs.)"], ["Orders", "", "", 310.0], ["Net Bank Settlement (A)", "", "", 300.0]]),
            "Orders": group(["NEFT ID", "Neft Type", "Payment Date", "Bank Settlement Value (Rs.)"], [[f"N{tag} ", "Prepaid", f"{day(6)}", 200.0], [f"N{tag}", "Prepaid", f"{day(6)}", 110.0]]),
            "Ads": group(["NEFT ID", "Payment Date", "Settlement Value (Rs.)"], [[f"N{tag}", f"{day(6)}", -10.0]])})
        found["FLIPKART"][m][name] = tmp_path / name
        name = f"AJIO PAYMENT REPORT {tag}.xlsx"
        clearing = f"{day(6):%d.%m.%Y}"
        write_sheets(tmp_path / name, {"Sheet1": (["DT", "VENDORCODE", "AMOUNT", "CLEARINGDOC", "CLEARINGDOCUMENTDATE"],
                                                  [["KP", "1", "100.00", f"K{tag}", clearing], ["KP", "2", "-10.00", f"K{tag}", clearing], ["G4", "1", "77.00", f"K{tag}", clearing]])})
        found["AJIO"][m][name] = tmp_path / name
    return found


def october(tmp_path, *more):
    return bank.read(tally(tmp_path / "DEMO OCT-2026 .xlsx", [
        receipt(date(2026, 10, 5), "1", "Myntra Designs Pvt Ltd", 200.0), receipt(date(2026, 10, 6), "2", "Flipkart Internet Pvt Ltd", 300.0),
        receipt(date(2026, 10, 7), "3", "Reliance Retail Limited ( AJIO ) Sale", 90.0), receipt(date(2026, 10, 8), "4", "NYKAA ( SALES )", 55.0),
        receipt(date(2026, 10, 9), "5", "Some Person", 5.0), *more]))


def test_the_whole_way_from_the_files_to_the_summary(tmp_path):
    r = pipeline.build([october(tmp_path)], reports(tmp_path, [OCT]), [], date(2026, 12, 1))
    by = {s["portal"]: s for s in r.summary}
    assert (by["MYNTRA"]["payouts"], by["MYNTRA"]["paid"], by["MYNTRA"]["found"], by["MYNTRA"]["missing"], by["MYNTRA"]["state"]) == (2, 1200.0, 200.0, 1000.0, "Payout not in the bank")
    assert by["FLIPKART"]["state"] == by["AJIO"]["state"] == "All found"
    assert by["NYKAA"]["paid"] is None and by["NYKAA"]["received"] == 55.0          # no payout report: not known, never 0
    assert [(x.payout.ref, x.status) for x in r.check] == [("U1OCT-26", match.NOT_IN_BANK)]
    assert "No Tally bank file yet for Nov-26" in r.notes
    text = pipeline.message(r)
    assert "1 payout not in the bank: ₹1,000.00" in text and "Person" not in text
    sheets = pipeline.sheets(r, [("a.xlsx", "v1")])
    total = [x for x in sheets["SUMMARY"][1] if x[1] == "ALL"][0]
    assert total[8] == 650.0                                                        # Tally's own total of the month
    data = pipeline.dashboard_data(r, "id")
    assert data["check_count"] == 1 and data["months"][0]["month"] == "2026-10" and "Person" not in str(data)
    path = write_sheets(tmp_path / "BANK MATCH.xlsx", sheets)
    assert pipeline.last_sources(path) == {("a.xlsx", "v1")} and pipeline.last_sources(None) == set()


def test_a_report_with_days_missing_or_none_at_all_is_named_and_shows_no_figure(tmp_path):
    r = pipeline.build([october(tmp_path)], reports(tmp_path, [OCT], partial=[OCT]), [], date(2026, 11, 1))
    by = {s["portal"]: s for s in r.summary}
    assert by["MYNTRA"]["paid"] is None and by["MYNTRA"]["received"] == 200.0
    assert any("PARTIAL" in n for n in r.notes)
    r = pipeline.build([october(tmp_path)], reports(tmp_path, []) | {p: {date(2026, 9, 1): {}, OCT: {}} for p in payouts.PORTALS}, [], date(2026, 11, 1))
    assert all(s["paid"] is None for s in r.summary) and not r.check
    assert "Myntra: no payment report of Oct-26, its bank entries are not checked" in r.notes
    assert "Every payout" not in pipeline.message(r)


def test_a_flipkart_file_that_does_not_add_up_to_its_own_total_is_left_out(tmp_path):
    found = reports(tmp_path, [OCT])
    name, path = next(iter(found["FLIPKART"][OCT].items()))
    write_sheets(path, {"Summary of report": (["a", "", "", "x"], [["Line Item", "", "", "Amount Settled (Rs.)"], ["Net Bank Settlement (A)", "", "", 999.0]]),
                        "Orders": (["Payment Details", "", "", ""], [["NEFT ID", "Neft Type", "Payment Date", "Bank Settlement Value (Rs.)"], ["N", "Prepaid", "2026-10-06", 300.0]])})
    r = pipeline.build([october(tmp_path)], found, [], date(2026, 11, 1))
    assert next(s for s in r.summary if s["portal"] == "FLIPKART")["paid"] is None
    assert any("Net Bank Settlement" in n for n in r.notes)
