"""Payment reconciliation (workings/payment_recon): what each order line should get against what it got."""
from datetime import date, datetime
from types import SimpleNamespace

import polars as pl
from python_calamine import CalamineWorkbook

from edots.workings.payment_recon import recon, report

TODAY = date(2026, 12, 12)
OLD = datetime(2026, 9, 5)          # due: over 60 days before TODAY
NEW = datetime(2026, 12, 1)         # not due yet
PAID = datetime(2026, 12, 10)       # the latest payment in the data


def problems(rec) -> dict:
    return dict(zip(rec.problems["ORDER ID"].to_list(), rec.problems["PROBLEM"].to_list()))


def myntra(rows):
    base = {"ACCOUNT": "MAIN", "ORDER DATE": OLD, "ORDER MONTH": datetime(OLD.year, OLD.month, 1), "STORE ORDER ID": "",
            "ORDER LINE ID": "", "SELLER SKU CODE": "SKU1", "QTY": 1, "SALE PRICE (FINAL AMOUNT)": 1000.0,
            "PORTAL ORDER STATUS": "Complete", "FINAL STATUS": "Delivered", "RETURN CREATED DATE": None, "RTO DATE": None,
            "FWD SETTLED AMT": 800.0, "FWD PAYMENT DATE": PAID, "COMMISSION": -150.0, "FWD LOGISTICS": -40.0, "TCS + TDS": -10.0,
            "REVERSE SETTLED AMT": None, "RETURN LOGISTICS FEE": None, "SPF / NOD AMT": None,
            "NET SETTLEMENT": 800.0, "PAYMENT STATUS": "Settled"}
    return pl.DataFrame([{**base, **r} for r in rows], infer_schema_length=None)


def test_myntra_delivered_paid_short_and_unpaid():
    raw = myntra([
        {"STORE ORDER ID": "ok", "ORDER LINE ID": "1"},
        {"STORE ORDER ID": "short", "ORDER LINE ID": "2", "FWD SETTLED AMT": 700.0, "NET SETTLEMENT": 700.0},
        {"STORE ORDER ID": "unpaid", "ORDER LINE ID": "3", "FWD SETTLED AMT": None, "NET SETTLEMENT": None,
         "PAYMENT STATUS": "Payment Pending"},
        {"STORE ORDER ID": "recent", "ORDER LINE ID": "4", "ORDER DATE": NEW, "FWD SETTLED AMT": None,
         "NET SETTLEMENT": None},
        {"STORE ORDER ID": "taken", "ORDER LINE ID": "5", "REVERSE SETTLED AMT": -800.0, "NET SETTLEMENT": 0.0},
    ])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    # "taken": Myntra took the money back by a reverse settlement after the month-end status: a late return, no problem
    assert problems(rec) == {"short": "Short paid", "unpaid": "Not paid"}
    assert rec.lines.filter(pl.col("ORDER ID") == "taken")["STATUS"].item() == "Customer Return"
    short = rec.lines.filter(pl.col("ORDER ID") == "short")
    assert short["SHOULD GET"].item() == 800.0 and short["DIFFERENCE"].item() == -100.0


def test_myntra_returns_rto_cancelled_and_not_dispatched():
    ret = {"FINAL STATUS": "Customer Return", "RETURN CREATED DATE": datetime(2026, 9, 20), "RETURN LOGISTICS FEE": -60.0,
           "REVERSE SETTLED AMT": -1000.0}
    raw = myntra([
        {**ret, "STORE ORDER ID": "fair", "ORDER LINE ID": "1", "NET SETTLEMENT": -260.0},
        {**ret, "STORE ORDER ID": "over", "ORDER LINE ID": "2", "NET SETTLEMENT": -400.0},
        {**ret, "STORE ORDER ID": "lost", "ORDER LINE ID": "3", "NET SETTLEMENT": -260.0},
        {**ret, "STORE ORDER ID": "claimed", "ORDER LINE ID": "4", "NET SETTLEMENT": -260.0},
        {"STORE ORDER ID": "rto", "ORDER LINE ID": "5", "FINAL STATUS": "RTO", "PORTAL ORDER STATUS": "RTO",
         "FWD SETTLED AMT": None, "NET SETTLEMENT": -300.0, "COMMISSION": None, "FWD LOGISTICS": -40.0, "TCS + TDS": None},
        {"STORE ORDER ID": "cancel", "ORDER LINE ID": "6", "FINAL STATUS": "Cancelled", "PORTAL ORDER STATUS": "Cancelled",
         "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
        {"STORE ORDER ID": "stuck", "ORDER LINE ID": "7", "FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed",
         "ORDER DATE": datetime(2026, 12, 1), "FWD SETTLED AMT": None, "NET SETTLEMENT": None},
    ])
    back = {"1": "Return Received", "2": "Return Received", "3": "", "4": "SPF Paid"}
    rec = recon.reconcile("MYNTRA", raw, TODAY, back)
    assert problems(rec) == {"over": "Charged more than return fee", "lost": "Debited, item not received",
                             "rto": "Charged more than RTO fee", "stuck": "Not dispatched in 7 days"}
    assert rec.lines.filter(pl.col("ORDER ID") == "fair")["SHOULD GET"].item() == -260.0
    # without the SPF master no line is called not received
    assert "lost" not in problems(recon.reconcile("MYNTRA", raw, TODAY))


def test_flipkart_should_is_the_settlement_before_money_taken_back():
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SKU": "S", "QTY": 1, "SALE VALUE": 600.0,
            "OMS STATUS": "", "FINAL STATUS": "Delivered", "DISPATCHED DATE": "2026-09-06", "RETURN DATE": None,
            "MARKETPLACE FEE": -90.0, "REVERSE SHIPPING FEE": None, "REFUND": None, "TCS": -3.0, "TDS": -2.0,
            "NET SETTLEMENT": 505.0, "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([
        {**base, "ORDER ID": "ok"},
        {**base, "ORDER ID": "reverse", "REVERSE SHIPPING FEE": -45.0, "NET SETTLEMENT": 460.0},
        {**base, "ORDER ID": "nopay", "NET SETTLEMENT": None, "PAYMENT STATUS": "Payment Pending"},
        {**base, "ORDER ID": "noreport", "NET SETTLEMENT": None, "PAYMENT STATUS": "No Payment Report"},
        # Flipkart's marketplace fee holds the reverse shipping fee (90 + 45), and its Taxes add 18 % GST on it
        {**base, "ORDER ID": "ret", "FINAL STATUS": "Customer Return", "REFUND": -600.0, "REVERSE SHIPPING FEE": -45.0,
         "MARKETPLACE FEE": -135.0, "NET SETTLEMENT": -164.3, "OMS STATUS": "RETURN RECEIVED"},
        {**base, "ORDER ID": "late", "REFUND": -600.0, "NET SETTLEMENT": -164.3, "MARKETPLACE FEE": -135.0},
    ], infer_schema_length=None)
    rec = recon.reconcile("FLIPKART", raw, TODAY)
    assert problems(rec) == {"reverse": "Short paid", "nopay": "Not paid"}
    assert rec.left_out == 1                                     # its month has no payment report: not shown as 0
    assert rec.lines.filter(pl.col("ORDER ID") == "ret")["SHOULD GET"].item() == -164.3
    # refunded after the return window: a return, not "Payment taken back"
    assert rec.lines.filter(pl.col("ORDER ID") == "late")["STATUS"].item() == "Customer Return"


def test_ajio_uses_the_ledger_and_leaves_out_monthly_file_payments():
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SELLER SKU": "S", "QTY": 1, "SALE VALUE": 700.0,
            "INVOICE VALUE": 700.0, "OMS STATUS": "", "FINAL STATUS": "Delivered", "SHIPMENT DATE": "2026-09-06",
            "RETURN CREATED DATE": None, "INVOICE PAID": 700.0, "CREDIT NOTE DEBIT": None, "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([
        {**base, "CUST ORDER NO": "ok"},
        {**base, "CUST ORDER NO": "short", "INVOICE PAID": 650.0},
        {**base, "CUST ORDER NO": "file", "INVOICE PAID": 700.0, "PAYMENT STATUS": "As per monthly file"},
        {**base, "CUST ORDER NO": "late", "ORDER DATE": datetime(2026, 11, 1), "INVOICE PAID": None},
    ], infer_schema_length=None)
    rec = recon.reconcile("AJIO", raw, TODAY)
    assert problems(rec) == {"short": "Short paid"}             # 60 days: November not due yet
    assert rec.left_out == 1 and recon.month_text(rec.left_out_months) == "Sep-26"
    s = recon.summary(rec)
    assert s["ORDER MONTH"].to_list()[-1] == "TOTAL"
    assert s.filter(pl.col("ORDER MONTH") == "TOTAL")["NOT DUE YET"].item() == 1


def test_due_is_counted_to_the_latest_payment_not_today():
    raw = myntra([{"STORE ORDER ID": "a", "ORDER LINE ID": "1", "FWD PAYMENT DATE": datetime(2026, 9, 30)},
                  {"STORE ORDER ID": "b", "ORDER LINE ID": "2", "ORDER DATE": datetime(2026, 9, 20),
                   "FWD SETTLED AMT": None, "FWD PAYMENT DATE": None, "NET SETTLEMENT": None}])
    # payment reports end 30 Sep: an order of 20 Sep is not due yet, whatever today is
    assert problems(recon.reconcile("MYNTRA", raw, TODAY)) == {}
    # no payment at all: nothing is due, nothing is called not paid
    none = raw.with_columns(pl.lit(None, dtype=pl.Datetime("us")).alias("FWD PAYMENT DATE"))
    assert recon.reconcile("MYNTRA", none, TODAY).lines["DUE"].sum() == 0


def test_workbook_is_a_heading_and_data_only(tmp_path):
    raw = myntra([{"STORE ORDER ID": "short", "ORDER LINE ID": "2", "FWD SETTLED AMT": 700.0, "NET SETTLEMENT": 700.0}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    path = report.write(rec, tmp_path / report.file_name(SimpleNamespace(portal="MYNTRA", raw=raw)))
    assert path.name == "MYNTRA PAYMENT RECON SEP-26 TO SEP-26.xlsx"
    wb = CalamineWorkbook.from_path(str(path))
    assert wb.sheet_names == ["SUMMARY", "PROBLEM LIST"]
    summary = wb.get_sheet_by_name("SUMMARY").to_python()
    assert summary[0] == recon.SUMMARY_COLS and summary[1][0] == "2026-09-01" and summary[-1][0] == "TOTAL"
    problem = wb.get_sheet_by_name("PROBLEM LIST").to_python()
    assert problem[0][:3] == ["ORDER DATE", "ACCOUNT", "ORDER ID"] and len(problem) == 2


def test_spf_master_return_results(tmp_path):
    from edots.workings.core.xlsx import write_sheets
    path = write_sheets(tmp_path / "m.xlsx", {"MAIN": (["order_line_id", "OMSGURU STATUS", "SPF PAID"],
                                                       [[101.0, "RETURN RECEIVED", None], [102, "", 500]])})
    assert report.back_of(path) == {"101": "Return Received", "102": "SPF Paid"}


def test_ajio_debited_return_not_back_by_the_spf_master():
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SELLER SKU": "S", "QTY": 1, "SALE VALUE": 700.0,
            "INVOICE VALUE": 700.0, "OMS STATUS": "", "FINAL STATUS": "Customer Return", "SHIPMENT DATE": "2026-09-06",
            "RETURN CREATED DATE": datetime(2026, 9, 20), "INVOICE PAID": 700.0, "CREDIT NOTE DEBIT": -700.0,
            "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([{**base, "CUST ORDER NO": o} for o in ("lost", "back", "omsback", "nopick", "unknown")],
                       infer_schema_length=None)
    raw = raw.with_columns(pl.when(pl.col("CUST ORDER NO") == "omsback").then(pl.lit("Return Received ERP"))
                             .otherwise(pl.col("OMS STATUS")).alias("OMS STATUS"))
    back = {"lost|S": "", "back|S": "Return Received", "omsback|S": "", "nopick|S": "Not Picked Up"}
    rec = recon.reconcile("AJIO", raw, TODAY, back)
    assert problems(rec) == {"lost": "Debited, item not received"}
    assert rec.problems["WHAT TO DO"].to_list() == ["Raise SPF claim"]
    # without the SPF master no line is called not received
    assert problems(recon.reconcile("AJIO", raw, TODAY)) == {}


def test_ajio_spf_master_return_results(tmp_path):
    from edots.workings.core.xlsx import write_sheets
    head = ["Cust Order No", "SELLER SKU", "OMSGURU STATUS", "MANUAL RETURN STATUS", "COURIER PICKUP", "3PL Delivery Status"]
    path = write_sheets(tmp_path / "a.xlsx", {
        "RETURN DELIVERED": (head, [["A1", "S1", "Return Received POD", None, None, "RETURN DELIVERED"],
                                    ["A2", "S2", "", "", None, "RETURN DELIVERED"]]),
        "RETURN IN TRANSIT": (head, [["A3", "S3", "", "", "NOT PICKED UP", ""],
                                     ["A4", "S4", "", "", None, "PICKUP CANCELLED"],
                                     ["A5", "S5", "", "Return Received", None, ""]]),
        "SUMMARY": (["ACCOUNT"], [["X"]])})
    assert report.ajio_back_of(path) == {"A1|S1": "Return Received", "A2|S2": "", "A3|S3": "Not Picked Up",
                                         "A4|S4": "Not Picked Up", "A5|S5": "Return Received"}


def _ajio(rows):
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SELLER SKU": "S", "QTY": 1, "SALE VALUE": 2000.0,
            "INVOICE VALUE": 1500.0, "OMS STATUS": "", "FINAL STATUS": "Delivered", "SHIPMENT DATE": "2026-09-06",
            "RETURN CREATED DATE": None, "INVOICE PAID": 1498.5, "CREDIT NOTE DEBIT": None, "PAYMENT DATE": PAID,
            "PAYMENT STATUS": "Settled"}
    return pl.DataFrame([{**base, **r} for r in rows], infer_schema_length=None)


def test_ajio_tds_kept_on_the_g4_is_no_problem():
    # AJIO's G4 pays the invoice less 0.1 % TDS and its IC takes back the full value: neither is short paid
    raw = _ajio([{"CUST ORDER NO": "sold"},
                 {"CUST ORDER NO": "returned", "FINAL STATUS": "Customer Return", "CREDIT NOTE DEBIT": -1500.0,
                  "RETURN CREATED DATE": datetime(2026, 9, 20)},
                 {"CUST ORDER NO": "twice", "FINAL STATUS": "Customer Return", "CREDIT NOTE DEBIT": -3000.0,
                  "RETURN CREATED DATE": datetime(2026, 9, 20)},
                 {"CUST ORDER NO": "short", "INVOICE PAID": 1400.0}])
    rec = recon.reconcile("AJIO", raw, TODAY)
    assert problems(rec) == {"twice": "Charged more than return fee", "short": "Short paid"}
    should = dict(zip(rec.lines["ORDER ID"], rec.lines["SHOULD GET"]))
    assert should["sold"] == 1498.5 and should["returned"] == -1.5


def test_ajio_no_invoice_value_is_not_known_never_should_get_0():
    rec = recon.reconcile("AJIO", _ajio([{"CUST ORDER NO": "novalue", "INVOICE VALUE": 0.0, "INVOICE PAID": 400.0}]), TODAY)
    assert rec.lines["SHOULD GET"].to_list() == [None] and not rec.problems.height and rec.no_value == 1
    assert recon.summary(rec).filter(pl.col("ORDER MONTH") == "TOTAL")["SHOULD GET"].item() == 0


def test_ajio_delivered_line_with_its_money_taken_back_for_a_return_is_a_return():
    # the RTV report has no return, yet AJIO's credit note took the money back and OMSGuru shows the item came back
    raw = _ajio([{"CUST ORDER NO": "back", "OMS STATUS": "Return Received", "CREDIT NOTE DEBIT": -1500.0},
                 {"CUST ORDER NO": "rto", "OMS STATUS": "Cancelled Return Received", "CREDIT NOTE DEBIT": -1500.0},
                 {"CUST ORDER NO": "kept", "OMS STATUS": "Delivered", "CREDIT NOTE DEBIT": -1500.0}])
    rec = recon.reconcile("AJIO", raw, TODAY)
    assert dict(zip(rec.lines["ORDER ID"], rec.lines["STATUS"])) == {"back": "Customer Return", "rto": "RTO",
                                                                      "kept": "Delivered"}
    assert problems(rec) == {"kept": "Payment taken back"}


def test_myntra_settles_on_what_the_customer_paid_and_the_coupon_is_no_short_payment():
    # final amount 675, the customer paid 581 (a coupon): Myntra pays 581 less its fees, as its payment file shows
    raw = myntra([{"STORE ORDER ID": "coupon", "ORDER LINE ID": "1", "SALE PRICE (FINAL AMOUNT)": 675.0,
                   "CUSTOMER PAID": 581.0, "COMMISSION": -34.279, "FWD LOGISTICS": -36.58, "TCS + TDS": -3.32,
                   "FWD SETTLED AMT": 506.821, "NET SETTLEMENT": 506.821},
                  {"STORE ORDER ID": "short", "ORDER LINE ID": "2", "SALE PRICE (FINAL AMOUNT)": 675.0,
                   "CUSTOMER PAID": 581.0, "COMMISSION": -34.279, "FWD LOGISTICS": -36.58, "TCS + TDS": -3.32,
                   "FWD SETTLED AMT": 450.0, "NET SETTLEMENT": 450.0}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert problems(rec) == {"short": "Short paid"}
    assert rec.coupon == 188.0


def test_ajio_return_with_a_ticket_already_raised_is_no_new_claim():
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SELLER SKU": "S", "QTY": 1, "SALE VALUE": 700.0,
            "INVOICE VALUE": 700.0, "OMS STATUS": "", "FINAL STATUS": "Customer Return", "SHIPMENT DATE": "2026-09-06",
            "RETURN CREATED DATE": datetime(2026, 9, 20), "INVOICE PAID": 699.3, "CREDIT NOTE DEBIT": -700.0,
            "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([{**base, "CUST ORDER NO": o} for o in ("lost", "ticket")], infer_schema_length=None)
    rec = recon.reconcile("AJIO", raw, TODAY, {"lost|S": "", "ticket|S": "Claim Raised"})
    assert problems(rec) == {"lost": "Debited, item not received"}


def test_myntra_royalty_and_other_forward_charges_are_fees():
    # Myntra MAIN, Jul-26: 581 paid, Myntra takes commission, TCS, TDS, logistics and a 1.18 % royalty
    # (fwdAdditionalCharges) off it and pays 533.51
    raw = myntra([{"STORE ORDER ID": "royalty", "ORDER LINE ID": "1", "SALE PRICE (FINAL AMOUNT)": 675.0,
                   "CUSTOMER PAID": 581.0, "COMMISSION": -13.71, "FWD LOGISTICS": -23.6, "TCS + TDS": -3.319,
                   "OTHER FWD CHARGES": -6.856, "FWD SETTLED AMT": 533.514, "NET SETTLEMENT": 533.514}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert problems(rec) == {}
    assert rec.lines["SHOULD GET"].item() == 533.52
