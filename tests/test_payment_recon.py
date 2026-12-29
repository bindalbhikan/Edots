"""Payment reconciliation (workings/payment_recon): what each order line should get against what it got."""
from datetime import date, datetime
from types import SimpleNamespace

import polars as pl
from python_calamine import CalamineWorkbook

from edots.workings.payment_recon import dash, recon, report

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
           "REVERSE SETTLED AMT": -900.0}
    raw = myntra([
        {**ret, "STORE ORDER ID": "fair", "ORDER LINE ID": "1", "NET SETTLEMENT": -100.0},
        {**ret, "STORE ORDER ID": "over", "ORDER LINE ID": "2", "NET SETTLEMENT": -400.0},
        {**ret, "STORE ORDER ID": "lost", "ORDER LINE ID": "3", "NET SETTLEMENT": -100.0},
        {**ret, "STORE ORDER ID": "claimed", "ORDER LINE ID": "4", "NET SETTLEMENT": -100.0},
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
    assert rec.lines.filter(pl.col("ORDER ID") == "fair")["SHOULD GET"].item() == -100.0
    # the item never came: what is lost is the sale money Myntra took back, not the paise the return is short by; the SPF bot claims it
    assert {p["name"]: p["amount"] for p in dash.summary(rec, TODAY)["problems"]}["Debited, item not received"] == 900.0
    assert rec.lines.filter(pl.col("ORDER ID") == "lost")["CLAIM AMOUNT"].item() is None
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


def test_a_claim_flipkart_paid_is_right_money_and_settles_the_return():
    # its Protection Fund pays 50 to 80 % of the sale for an item lost or damaged, and gives small fees back
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SKU": "S", "QTY": 1, "SALE VALUE": 600.0, "OMS STATUS": "",
            "FINAL STATUS": "RTO", "DISPATCHED DATE": "2026-09-06", "RETURN DATE": datetime(2026, 9, 20), "MARKETPLACE FEE": 0.0,
            "REFUND": -600.0, "PROTECTION FUND": None, "TCS": 0.0, "TDS": 0.0, "NET SETTLEMENT": 0.0, "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([{**base, "ORDER ID": "lost", "PROTECTION FUND": 380.0, "NET SETTLEMENT": 380.0},
                        {**base, "ORDER ID": "fee", "PROTECTION FUND": 58.0, "NET SETTLEMENT": 58.0},
                        {**base, "ORDER ID": "extra", "NET SETTLEMENT": 380.0}], infer_schema_length=None)
    rec = recon.reconcile("FLIPKART", raw, TODAY)
    got = {r["ORDER ID"]: (r["SHOULD GET"], r["COVERED"]) for r in rec.lines.to_dicts()}
    assert got == {"lost": (380.0, True), "fee": (58.0, False), "extra": (0.0, False)}
    assert "lost" not in problems(rec) and "fee" not in problems(rec) and "extra" in problems(rec)


def test_flipkart_claims_of_the_monthly_files_are_read():
    # the owner's monthly file (a month with no Settled Transactions file) names the Protection Fund "Claim"
    from edots.workings.business_report import flipkart
    monthly = pl.DataFrame({"oi": ["1", "2"], "sale amount": ["500", "500"], "refund": ["-500", None], "claim": ["320.5", None],
                            "payout": ["320.5", "430"], "_month": [datetime(2026, 3, 1)] * 2, "_file": ["f"] * 2})
    out = flipkart.settlement(flipkart.monthly_settled(monthly, set())).sort("oi")
    assert out["PROTECTION FUND"].to_list() == [320.5, 0.0] and out["NET SETTLEMENT"].to_list() == [320.5, 430.0]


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


def test_ajio_an_invoice_not_cleared_is_not_received_and_a_month_with_nothing_due_is_empty():
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SELLER SKU": "S", "QTY": 1, "SALE VALUE": 700.0, "INVOICE VALUE": 700.0, "OMS STATUS": "",
            "FINAL STATUS": "Delivered", "SHIPMENT DATE": "2026-09-06", "RETURN CREATED DATE": None, "INVOICE PAID": None, "CREDIT NOTE DEBIT": None,
            "PAYMENT DATE": None, "PAYMENT STATUS": "Invoiced, Not Paid Yet", "INVOICE TO COME": 699.3, "CREDIT NOTE TO COME": None}
    raw = pl.DataFrame([
        {**base, "CUST ORDER NO": "paid", "INVOICE PAID": 699.3, "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled", "INVOICE TO COME": None},
        {**base, "CUST ORDER NO": "late"},
        {**base, "CUST ORDER NO": "back", "OMS STATUS": "Return Received", "INVOICE TO COME": -0.7, "CREDIT NOTE TO COME": -700.0},
        {**base, "CUST ORDER NO": "new", "ORDER DATE": datetime(2026, 11, 20), "ORDER MONTH": datetime(2026, 11, 1)},
        # an old month: its orders are not known, only a cancelled one is
        {**base, "CUST ORDER NO": "old", "FINAL STATUS": "Cancelled", "ORDER DATE": datetime(2026, 8, 20), "ORDER MONTH": datetime(2026, 8, 1),
         "INVOICE VALUE": None, "INVOICE TO COME": None},
    ], infer_schema_length=None)
    rec = recon.reconcile("AJIO", raw, TODAY)
    assert problems(rec) == {"late": "Not paid"}
    assert dict(rec.lines.select("ORDER ID", "TO COME").iter_rows())["new"] == 699.3
    s = {r["ORDER MONTH"]: r for r in recon.summary(rec).iter_rows(named=True)}
    assert s["TOTAL"]["RECEIVED"] == 699.3
    november = next(v for k, v in s.items() if k.startswith("2026-11"))
    assert [november[c] for c in ("SHOULD GET", "RECEIVED", "TO CLAIM", "NOT DUE YET")] == [None, None, None, 1]
    august = next(v for k, v in s.items() if k.startswith("2026-08"))
    assert [august[c] for c in ("SHOULD GET", "RECEIVED", "DIFFERENCE", "TO CLAIM", "PAYOUT MISSING")] == [None] * 5 and august["CANCELLED"] == 1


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
    head = ["Cust Order No", "SELLER SKU", "OMSGURU STATUS", "MANUAL RETURN STATUS", "COURIER PICKUP", "3PL Delivery Status", "IC REVERSE"]
    path = write_sheets(tmp_path / "a.xlsx", {
        "RETURN DELIVERED": (head, [["A1", "S1", "Return Received POD", None, None, "RETURN DELIVERED", 400],
                                    ["A2", "S2", "", "", None, "RETURN DELIVERED", 400]]),
        "RETURN IN TRANSIT": (head, [["A3", "S3", "", "", "NOT PICKED UP", "", None],
                                     ["A4", "S4", "", "", None, "PICKUP CANCELLED", None],
                                     ["A5", "S5", "", "Return Received", None, "", None],
                                     ["A6", "S6", "", "", "PICKUP CANCELLED", "PICKUP CANCELLED", 400]]),       # the money is taken: a piece is due
        "SUMMARY": (["ACCOUNT"], [["X"]])})
    assert report.ajio_back_of(path) == {"A1|S1": "Return Received", "A2|S2": "", "A3|S3": "Not Picked Up",
                                         "A4|S4": "Not Picked Up", "A5|S5": "Return Received", "A6|S6": ""}


def _ajio(rows):
    base = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SELLER SKU": "S", "QTY": 1, "SALE VALUE": 2000.0,
            "INVOICE VALUE": 1500.0, "OMS STATUS": "", "FINAL STATUS": "Delivered", "SHIPMENT DATE": "2026-09-06",
            "RETURN CREATED DATE": None, "INVOICE PAID": 1498.5, "CREDIT NOTE DEBIT": None, "PAYMENT DATE": PAID,
            "PAYMENT STATUS": "Settled"}
    return pl.DataFrame([{**base, **r} for r in rows], infer_schema_length=None)


def test_flipkart_returned_per_its_order_report_is_no_unpaid_delivery():
    """25 Dec 2026: 250 orders of Feb and Mar 2026 were called Not paid. Flipkart's order report has them RETURNED, its returns reports of
    those months are not whole. An item only the Sales Report has may have come back too: not known, never a claim."""
    line = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SKU": "S", "QTY": 1, "SALE VALUE": 500.0, "FINAL STATUS": "Delivered",
            "DELIVERED DATE": datetime(2026, 9, 10), "PORTAL ORDER STATUS": "RETURNED", "SOURCE": "Orders report", "NET SETTLEMENT": None,
            "PAYMENT STATUS": "Payment Pending"}
    raw = pl.DataFrame([{**line, **r} for r in (
        {"ORDER ID": "back"}, {"ORDER ID": "never there", "DELIVERED DATE": None}, {"ORDER ID": "sales report", "PORTAL ORDER STATUS": "DELIVERED",
         "SOURCE": "Sales report"}, {"ORDER ID": "unpaid", "PORTAL ORDER STATUS": "DELIVERED"},
        {"ORDER ID": "paid", "PORTAL ORDER STATUS": "DELIVERED", "NET SETTLEMENT": 400.0, "SETTLED SALE": 500.0, "PAYMENT DATE": PAID,
         "PAYMENT STATUS": "Settled"})], infer_schema_length=None)
    rec = recon.reconcile("FLIPKART", raw, TODAY)
    got = {r["ORDER ID"]: (r["STATUS"], r["PROBLEM"]) for r in rec.lines.to_dicts()}
    assert got["back"] == ("Customer Return", None) and got["never there"] == ("RTO", None) and got["paid"] == ("Delivered", None)
    assert got["unpaid"] == ("Delivered", "Not paid") and "sales report" not in got and rec.left_out == 1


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
    total = recon.summary(rec).filter(pl.col("ORDER MONTH") == "TOTAL")
    assert total["SHOULD GET"].item() is None and total["ORDERS"].item() == 1       # nothing known is empty, not 0
    assert total["NOT DISPATCHED"].item() is None        # AJIO fills the shipment date with the label: not known here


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


def test_myntra_return_costs_only_the_logistics_as_its_reverse_line_gives_the_fees_back():
    # Myntra MAIN, Sep-26: 498 paid, 469.22 settled; the return takes 704.04 back = 498 less TCS, TDS and royalty, plus its
    # own logistics of 214.76. Commission, tax and royalty come back, so both logistics fees are what the return costs
    raw = myntra([{"STORE ORDER ID": "ret", "ORDER LINE ID": "1", "FINAL STATUS": "Customer Return", "CUSTOMER PAID": 498.0,
                   "RETURN CREATED DATE": datetime(2026, 9, 20), "COMMISSION": 0.0, "FWD LOGISTICS": 20.06, "TCS + TDS": 2.84,
                   "OTHER FWD CHARGES": 5.88, "FWD SETTLED AMT": 469.22, "RETURN LOGISTICS FEE": 214.76,
                   "REVERSE SETTLED AMT": -704.04, "NET SETTLEMENT": -234.82}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert rec.lines["SHOULD GET"].item() == -234.82 and rec.lines["DIFFERENCE"].item() == 0 and not rec.problems.height


def test_unpaid_orders_carry_an_estimated_amount_and_reach_the_claim_file(tmp_path):
    none = {"FWD SETTLED AMT": None, "NET SETTLEMENT": None, "COMMISSION": None, "FWD LOGISTICS": None, "TCS + TDS": None}
    raw = myntra([{"STORE ORDER ID": "ok", "ORDER LINE ID": "1"},
                  {"STORE ORDER ID": "unpaid", "ORDER LINE ID": "2", "SALE PRICE (FINAL AMOUNT)": 500.0, **none},
                  {"STORE ORDER ID": "novalue", "ORDER LINE ID": "3", "SALE PRICE (FINAL AMOUNT)": None, **none},
                  {"STORE ORDER ID": "new", "ORDER LINE ID": "4", "ORDER DATE": NEW, **none}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    line = rec.lines.filter(pl.col("ORDER ID") == "unpaid")
    # the paid line got 800 of 1,000: the unpaid one of 500 should bring about 400
    assert line["SHOULD GET"].item() == 400.0 and line["DIFFERENCE"].item() == -400.0 and line["ESTIMATED"].item()
    assert problems(rec) == {"unpaid": "Not paid", "novalue": "Not paid"} and rec.no_estimate == 1
    total = recon.summary(rec).tail(1)
    assert total["TO CLAIM"].item() == 400.0 and total["DIFFERENCE"].item() == -400.0
    wb = CalamineWorkbook.from_path(str(report.write_claims(rec, tmp_path / "c.xlsx")))
    rows = wb.get_sheet_by_name("CLAIM").to_python()
    assert len(rows) == 2 and dict(zip(*rows))["LINE ID"] == "2" and dict(zip(*rows))["CLAIM AMOUNT"] == 400.0
    shown = dash.summary(rec, TODAY)
    # the order without a sale value is counted, its amount is not
    assert shown["claim"] == {"count": 2, "valued": 1, "amount": 400.0, "estimated": 1}
    assert [o["order"] for o in shown["orders"]] == ["unpaid"]


def test_a_block_of_unpaid_orders_of_one_delivery_day_is_a_missing_payout_not_a_claim():
    none = {"FWD SETTLED AMT": None, "NET SETTLEMENT": None}
    d1, d2 = datetime(2026, 9, 10), datetime(2026, 9, 11)
    raw = myntra([*[{"STORE ORDER ID": f"p{i}", "ORDER LINE ID": f"p{i}", "DELIVERED DATE": d} for d in (d1, d2) for i in range(20)],
                  *[{"STORE ORDER ID": f"m{i}", "ORDER LINE ID": f"m{i}", "DELIVERED DATE": d1, **none} for i in range(12)],
                  {"STORE ORDER ID": "single", "ORDER LINE ID": "s", "DELIVERED DATE": d2, **none}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    found = problems(rec)
    assert found.pop("single") == "Not paid" and set(found.values()) == {"Not paid, payout missing"} and len(found) == 12
    assert rec.claims["ORDER ID"].to_list() == ["single"]
    shown = dash.summary(rec, TODAY)["missing"]
    assert shown["count"] == 12 and shown["amount"] == 9600.0 and shown["days"][0]["day"] == d1.date()
    assert shown["days"][0]["paid"] == rec.lines.filter(pl.col("ORDER ID") == "p0")["PAY DATE"][0]     # the payout to look for in the portal


def test_a_missing_payout_the_owner_said_to_leave_is_not_shown(monkeypatch):
    none = {"FWD SETTLED AMT": None, "NET SETTLEMENT": None}
    d1 = datetime(2026, 9, 10)
    raw = myntra([*[{"STORE ORDER ID": f"p{i}", "ORDER LINE ID": f"p{i}", "DELIVERED DATE": d1} for i in range(20)],
                  *[{"STORE ORDER ID": f"m{i}", "ORDER LINE ID": f"m{i}", "DELIVERED DATE": d1, **none} for i in range(12)]])
    account = raw["ACCOUNT"][0]
    monkeypatch.setattr(recon, "LEFT_BY_OWNER", {("MYNTRA", account): (d1.date(), d1.date())})
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert problems(rec) == {}
    shown = dash.summary(rec, TODAY)
    assert shown["missing"]["count"] == 0 and shown["left_out"] == 12 and shown["left_out_months"] == "Sep-26"
    month = recon.summary(rec).row(0, named=True)       # 29 Dec 2026: orders like any other in the counts, only their money is not known
    assert (month["ORDERS"], month["DELIVERED"], month["NOT DUE YET"]) == (32, 32, 0)
    assert (month["SHOULD GET"], month["RECEIVED"], month["DIFFERENCE"], month["PROBLEM ORDERS"]) == (16000.0, 16000.0, 0.0, 0)
    assert rec.lines.filter(pl.col("ORDER ID").str.starts_with("m"))["SHOULD GET"].null_count() == 12 and not rec.lines["ESTIMATED"].any()
    monkeypatch.setattr(recon, "LEFT_BY_OWNER", {("MYNTRA", "ELSE"): (d1.date(), d1.date())})
    assert len(problems(recon.reconcile("MYNTRA", raw, TODAY))) == 12


def test_money_paid_too_much_is_named_and_never_claimed():
    raw = myntra([{"STORE ORDER ID": "extra", "ORDER LINE ID": "1", "FWD SETTLED AMT": 900.0, "NET SETTLEMENT": 900.0},
                  {"STORE ORDER ID": "small", "ORDER LINE ID": "2", "FWD SETTLED AMT": 827.0, "NET SETTLEMENT": 827.0},
                  {"STORE ORDER ID": "kept", "ORDER LINE ID": "3", "FINAL STATUS": "Customer Return"},
                  {"STORE ORDER ID": "spf", "ORDER LINE ID": "4", "FINAL STATUS": "Customer Return", "REVERSE SETTLED AMT": -840.0,
                   "SPF / NOD AMT": 700.0, "NET SETTLEMENT": 660.0}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert problems(rec) == {"extra": "Received more than due", "kept": "Return money not taken back yet"}
    assert not rec.claims.height


def test_myntra_zone_rebate_of_its_own_warehouse_is_due_not_extra():
    # Myntra MAIN, Aug to Nov-26: an FBM order is settled Rs 22 or 27 above what the listed fees leave, and a return keeps it
    fbm = {"PO TYPE": "FBM"}
    ret = {"FINAL STATUS": "Customer Return", "RETURN CREATED DATE": datetime(2026, 9, 20), "RETURN LOGISTICS FEE": -60.0}
    raw = myntra([
        {**fbm, "STORE ORDER ID": "state", "ORDER LINE ID": "1", "FWD SETTLED AMT": 827.0, "NET SETTLEMENT": 827.0},
        {**fbm, "STORE ORDER ID": "zone", "ORDER LINE ID": "2", "FWD SETTLED AMT": 822.0, "NET SETTLEMENT": 822.0},
        {**fbm, "STORE ORDER ID": "far", "ORDER LINE ID": "3"},
        {**fbm, **ret, "STORE ORDER ID": "back", "ORDER LINE ID": "4", "FWD SETTLED AMT": 827.0, "REVERSE SETTLED AMT": -900.0, "NET SETTLEMENT": -73.0},
        {**fbm, **ret, "STORE ORDER ID": "over", "ORDER LINE ID": "5", "FWD SETTLED AMT": 822.0, "REVERSE SETTLED AMT": -915.0, "NET SETTLEMENT": -93.0},
        {**fbm, "STORE ORDER ID": "other", "ORDER LINE ID": "6", "FWD SETTLED AMT": 810.0, "NET SETTLEMENT": 810.0},
        {"PO TYPE": "PPMP", "STORE ORDER ID": "ours", "ORDER LINE ID": "7", "FWD SETTLED AMT": 827.0, "NET SETTLEMENT": 827.0}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    should = dict(zip(rec.lines["ORDER ID"].to_list(), rec.lines["SHOULD GET"].to_list()))
    assert should == {"state": 827.0, "zone": 822.0, "far": 800.0, "back": -73.0, "over": -78.0, "other": 800.0, "ours": 800.0}
    assert problems(rec) == {"over": "Charged more than return fee"}        # until 27 Dec 2026 the rebate hid the Rs 15


def test_received_extra_is_the_sum_of_the_orders_listed_for_it():
    raw = myntra([{"STORE ORDER ID": "extra", "ORDER LINE ID": "1", "FWD SETTLED AMT": 900.0, "NET SETTLEMENT": 900.0},
                  {"STORE ORDER ID": "small", "ORDER LINE ID": "2", "FWD SETTLED AMT": 800.02, "NET SETTLEMENT": 800.02},
                  {"STORE ORDER ID": "spf", "ORDER LINE ID": "4", "FINAL STATUS": "Customer Return", "REVERSE SETTLED AMT": -840.0,
                   "SPF / NOD AMT": 700.0, "NET SETTLEMENT": 660.0}])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert recon.summary(rec)["RECEIVED EXTRA"].to_list() == [100.0, 100.0]
    assert rec.problems["DIFFERENCE"].to_list() == [100.0]


def test_the_summary_is_the_sum_of_its_lines_and_the_worker_keeps_the_dashboard_keys():
    from pathlib import Path
    root = Path(__file__).parents[1]
    for file in ("worker/src/worker.js", "dashboard/src/index.js"):
        text = (root / file).read_text(encoding="utf-8")
        assert all(f'"{k}"' in text for k in dash.KEYS.values()), file
    rec = recon.reconcile("MYNTRA", myntra([{"STORE ORDER ID": "short", "ORDER LINE ID": "2", "FWD SETTLED AMT": 700.0,
                                             "NET SETTLEMENT": 700.0}]), TODAY)
    shown = dash.summary(rec, TODAY)
    assert shown["claim"]["amount"] == sum(m["claim"] for m in shown["months"]) == sum(o["amount"] for o in shown["orders"]) == 100.0


def test_the_recon_counts_a_return_whenever_it_came(monkeypatch, tmp_path):
    """25 Dec 2026: 10 of AJIO's 105 payment claims were orders that came back after the sale report's window (the next month's 14th)."""
    from types import SimpleNamespace

    from edots.workings.business_report import pipeline as bp
    from edots.workings.core import daily_reports
    seen = {}

    def build(files, _master, _cats, _first, *, all_returns=False):
        seen.update(names=[f["name"] for f in files], every=all_returns)
        return SimpleNamespace(portal="AJIO", input_log=None, raw=pl.DataFrame({"ORDER MONTH": [datetime(2026, 9, 1), datetime(2026, 10, 1), None],
                                                                               "QTY": [1, 1, 1]}))

    monkeypatch.setattr(bp, "build_ajio", build)
    monkeypatch.setattr(daily_reports, "read", lambda portal, kind, *_a: SimpleNamespace(files=[SimpleNamespace(path=tmp_path / f"{portal} {kind}.xlsx")]))
    files = [{"name": "month.xlsx"}]
    again = bp.every_return(SimpleNamespace(portal="AJIO"), files, pl.DataFrame(), {}, datetime(2026, 10, 1).date(), tmp_path)
    assert seen == {"names": ["month.xlsx", "AJIO returns.xlsx"], "every": True} and len(files) == 1
    assert again.raw["ORDER MONTH"].to_list() == [datetime(2026, 10, 1)]            # the report's own months only

    monkeypatch.setattr(daily_reports, "read", lambda *_a: 1 / 0)                   # Drive does not answer: the saved months' returns
    bp.every_return(SimpleNamespace(portal="AJIO"), files, pl.DataFrame(), {}, datetime(2026, 10, 1).date(), tmp_path)
    assert seen["names"] == ["month.xlsx"]


def test_a_problem_the_portal_put_right_after_its_newest_payment_file_is_none(tmp_path):
    unpaid = {"FWD SETTLED AMT": None, "NET SETTLEMENT": None, "FWD PAYMENT DATE": None, "PAYMENT STATUS": "Payment Pending"}
    raw = myntra([{"STORE ORDER ID": "ok", "ORDER LINE ID": "1"},
                  *({"STORE ORDER ID": o, "ORDER LINE ID": o, **unpaid} for o in ("later", "never", "twice", "twice2", "before", "unsaid")),
                  {"STORE ORDER ID": "extra", "ORDER LINE ID": "8", "FWD SETTLED AMT": 900.0, "NET SETTLEMENT": 900.0},
                  {"STORE ORDER ID": "still", "ORDER LINE ID": "9", "FWD SETTLED AMT": 900.0, "NET SETTLEMENT": 900.0}])
    raw = raw.with_columns(pl.col("STORE ORDER ID").replace("twice2", "twice"))
    head = ["ORDER DATE", "ORDER ID", "SKU", "PAYMENT STATUS", "PAID ON", "NET RECEIVED"]
    day, sku = date(2026, 12, 11), "SKU1"
    from edots.workings.core.xlsx import write_sheets
    path = write_sheets(tmp_path / "m.xlsx", [("ORDERS", head, [
        [OLD.date(), "later", sku, "PAID", day, 790.0], [OLD.date(), "never", sku, "UNPAID", None, None], [OLD.date(), "twice", sku, "PAID", day, 790.0],
        [OLD.date(), "twice", sku, "UNPAID", None, None], [OLD.date(), "before", sku, "PAID", date(2026, 12, 10), 790.0],
        [OLD.date(), "extra", sku, "PAID", day, 800.0], [OLD.date(), "still", sku, "PAID", day, 900.0]])])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    was = problems(rec)
    assert was == {**dict.fromkeys(("later", "never", "twice", "before", "unsaid"), "Not paid"), "extra": recon.EXTRA, "still": recon.EXTRA}
    assert recon.settled_since(rec, report.paid_right(path)) == 2
    assert problems(rec) == {k: v for k, v in was.items() if k not in ("later", "extra")}
    now = {r["ORDER ID"]: r for r in rec.lines.to_dicts()}
    assert (now["later"]["RECEIVED"], now["later"]["SHOULD GET"], now["later"]["DIFFERENCE"], now["later"]["PAY DATE"]) == (790.0, 790.0, 0.0, day)
    assert (now["extra"]["RECEIVED"], now["extra"]["DIFFERENCE"]) == (800.0, 0.0)
    assert "later" not in rec.claims["ORDER ID"].to_list() + rec.too_late["ORDER ID"].to_list() and not now["later"]["ESTIMATED"]
    assert rec.lines.height == raw.height


def test_every_order_is_in_one_column_of_the_summary():
    raw = myntra([{"STORE ORDER ID": o, "ORDER LINE ID": o, "FINAL STATUS": s, **({"FWD SETTLED AMT": None} if s == "In Transit" else {})} for o, s in
                  (("1", "Delivered"), ("2", "Customer Return"), ("3", "RTO"), ("4", "Cancelled"), ("5", "In Transit"))])
    s = recon.summary(recon.reconcile("MYNTRA", raw, TODAY)).row(0, named=True)
    assert s["IN TRANSIT"] == 1 and s["ORDERS"] == s["DELIVERED"] + s["RETURN + RTO"] + s["CANCELLED"] + s["IN TRANSIT"] == 5


def test_an_order_called_on_its_way_whose_sale_is_paid_follows_its_money():
    """26 Dec 2026: orders of the last days of a month kept the In Transit of its report, saved some days later, though they were paid since."""
    way = {"FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed", "DELIVERED DATE": None}
    none = {"FWD SETTLED AMT": None, "NET SETTLEMENT": None, "FWD PAYMENT DATE": None}
    raw = myntra([{"STORE ORDER ID": "sold", "ORDER LINE ID": "1", **way},
                  {"STORE ORDER ID": "back", "ORDER LINE ID": "2", **way, "REVERSE SETTLED AMT": -840.0, "NET SETTLEMENT": -40.0},
                  {"STORE ORDER ID": "claim", "ORDER LINE ID": "3", **way, **none, "SPF / NOD AMT": 125.0, "NET SETTLEMENT": 125.0, "PORTAL ORDER STATUS": "SH"},
                  {"STORE ORDER ID": "open", "ORDER LINE ID": "4", **way, **none, "PORTAL ORDER STATUS": "WP"}])
    lines = {r["ORDER ID"]: r for r in recon.reconcile("MYNTRA", raw, TODAY).lines.to_dicts()}
    assert {k: r["STATUS"] for k, r in lines.items()} == {"sold": "Delivered", "back": "Customer Return", "claim": "In Transit", "open": "In Transit"}
    assert lines["sold"]["PROBLEM"] is None and lines["open"]["PROBLEM"] == "Not dispatched in 7 days"

    line = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SKU": "S", "QTY": 1, "SALE VALUE": 500.0, "SOURCE": "Orders report", "MARKETPLACE FEE": -40.0,
            "DELIVERED DATE": None, "DISPATCHED DATE": OLD, "PORTAL ORDER STATUS": "UNDELIVERED", "FINAL STATUS": "In Transit", "SETTLED SALE": 500.0,
            "REFUND": 0.0, "NET SETTLEMENT": 450.0, "PAYMENT DATE": PAID, "PAYMENT STATUS": "Settled", "PAID AGAIN": False}
    raw = pl.DataFrame([{**line, "ORDER ID": k, **more} for k, more in {
        "sold": {}, "back": {"REFUND": -500.0, "NET SETTLEMENT": -47.2}, "paid again": {"REFUND": -500.0, "PAID AGAIN": True},
        "return paid again": {"REFUND": -500.0, "PAID AGAIN": True, "FINAL STATUS": "Customer Return", "RETURN DATE": datetime(2026, 9, 20)},
        # taken back by a Sale Amount below 0, with no refund; and a settlement of 0 with no sale in it, which is no payment
        "reversed": {"SALE REVERSED": -500.0, "NET SETTLEMENT": -7.0},
        "nothing yet": {"FINAL STATUS": "Delivered", "PORTAL ORDER STATUS": "DELIVERED", "SETTLED SALE": None, "SALE VALUE": None, "NET SETTLEMENT": 0.0}}.items()],
        infer_schema_length=None)
    lines = {r["ORDER ID"]: r for r in recon.reconcile("FLIPKART", raw, TODAY).lines.to_dicts()}
    assert {k: (r["STATUS"], r["TAKEN BACK"], r["PROBLEM"]) for k, r in lines.items()} == {
        # Flipkart also pays parcels it is bringing back: no proof of a delivery
        "sold": ("In Transit", 0.0, None), "back": ("RTO", -500.0, None), "paid again": ("In Transit", 0.0, None),
        "return paid again": ("Customer Return", 0.0, recon.NOT_BACK_YET), "reversed": ("RTO", -500.0, None),
        "nothing yet": ("Delivered", 0.0, recon.NOT_PAID)}
    assert lines["nothing yet"]["RECEIVED"] is None and lines["nothing yet"]["PAY DATE"] is None


def test_a_return_the_customer_kept_the_piece_of_keeps_the_sale():
    """29 Dec 2026: 21 AJIO returns the courier never took from the customer and 38 Flipkart returns never completed, their orders still
    DELIVERED, stood as money received too much. The customer has the piece, so the sale's money is ours."""
    ret = {"FINAL STATUS": "Customer Return", "RETURN CREATED DATE": datetime(2026, 9, 20)}
    raw = _ajio([{"CUST ORDER NO": "never taken", **ret}, {"CUST ORDER NO": "here", **ret}, {"CUST ORDER NO": "short", "INVOICE PAID": 1000.0, **ret},
                 {"CUST ORDER NO": "received", "OMS STATUS": "Return Received", **ret},
                 {"CUST ORDER NO": "never left", "FINAL STATUS": "RTO", "RETURN CREATED DATE": datetime(2026, 9, 20)}])
    sku = raw["SELLER SKU"][0]
    back = {f"{o}|{sku}": "Not Picked Up" for o in ("never taken", "short", "received", "never left")} | {f"here|{sku}": "Return Received"}
    rec = recon.reconcile("AJIO", raw, TODAY, back)
    assert problems(rec) == {"here": recon.NOT_BACK_YET, "short": "Short paid", "received": recon.NOT_BACK_YET, "never left": recon.NOT_BACK_YET}
    kept = rec.lines.filter(pl.col("ORDER ID") == "never taken")
    assert kept["STATUS"].item() == "Customer Return" and kept["SHOULD GET"].item() == 1498.5 and kept["DIFFERENCE"].item() == 0

    line = {"ORDER DATE": OLD, "ORDER MONTH": datetime(2026, 9, 1), "SKU": "S", "QTY": 1, "SALE VALUE": 500.0, "FINAL STATUS": "Customer Return",
            "RETURN DATE": datetime(2026, 9, 20), "SOURCE": "Orders report", "NET SETTLEMENT": 400.0, "SETTLED SALE": 500.0, "PAYMENT DATE": PAID,
            "PORTAL ORDER STATUS": "DELIVERED", "RETURN STATUS": "init", "PROTECTION FUND": None, "PAYMENT STATUS": "Settled"}
    raw = pl.DataFrame([{**line, **r} for r in (
        {"ORDER ID": "kept"}, {"ORDER ID": "completed", "RETURN STATUS": "completed"}, {"ORDER ID": "back", "PORTAL ORDER STATUS": "RETURNED"},
        {"ORDER ID": "not known", "RETURN STATUS": None},
        # only a small fee came in, the sale was never paid
        {"ORDER ID": "fee", "RETURN STATUS": "completed", "NET SETTLEMENT": 27.0, "SETTLED SALE": None, "PROTECTION FUND": 27.0})], infer_schema_length=None)
    rec = recon.reconcile("FLIPKART", raw, TODAY)
    assert problems(rec) == {"completed": recon.NOT_BACK_YET, "back": recon.NOT_BACK_YET, "not known": recon.NOT_BACK_YET}
    assert rec.lines.filter(pl.col("ORDER ID") == "kept")["DIFFERENCE"].item() == 0


def test_a_myntra_order_packed_long_ago_is_with_the_courier_not_ours_to_dispatch():
    """29 Dec 2026: 12 of 13 orders with the word "Dispatch or cancel" had been picked up months ago (every one asked at the courier)."""
    way = {"FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed", "FWD SETTLED AMT": None, "NET SETTLEMENT": None}
    raw = myntra([{**way, "STORE ORDER ID": "lost", "ORDER LINE ID": "1", "PICKED UP DATE": datetime(2026, 9, 7)},
                  {**way, "STORE ORDER ID": "day not known", "ORDER LINE ID": "2", "PICKED UP DATE": None},
                  {**way, "STORE ORDER ID": "on its way", "ORDER LINE ID": "3", "ORDER DATE": NEW, "PICKED UP DATE": datetime(2026, 12, 3)},
                  {**way, "STORE ORDER ID": "ours", "ORDER LINE ID": "4", "PORTAL ORDER STATUS": "WP", "PICKED UP DATE": None},
                  {**way, "STORE ORDER ID": "claimed", "ORDER LINE ID": "5", "PICKED UP DATE": datetime(2026, 9, 7)}])
    rec = recon.reconcile("MYNTRA", raw, TODAY, {"5": "SPF Accepted"})
    assert problems(rec) == {"lost": recon.NEVER_CAME, "day not known": recon.NEVER_CAME, "ours": "Not dispatched in 7 days"}
    todo = dict(zip(rec.problems["ORDER ID"], rec.problems["WHAT TO DO"]))
    assert todo["lost"] == "Ask the courier, then raise SPF claim" and todo["ours"] == "Dispatch or cancel"
    assert recon.summary(rec).filter(pl.col("ORDER MONTH") == "TOTAL")["NOT DISPATCHED"].item() == 1


def test_a_packed_order_the_orders_master_knows_better_is_no_claim(tmp_path):
    """29 Dec 2026: 6 of 17 "raise SPF claim" lines had come since, or their claim was accepted, paid or rejected."""
    from edots.workings.core.xlsx import write_sheets
    way = {"FINAL STATUS": "In Transit", "PORTAL ORDER STATUS": "Packed", "FWD SETTLED AMT": None, "NET SETTLEMENT": None,
           "PICKED UP DATE": datetime(2026, 9, 7)}
    says = {"out": ("WITH COURIER", ""), "lost": ("LOST WITH COURIER", "NOT RAISED, LAST DATE NOT KNOWN"), "rejected": ("LOST WITH COURIER", "REJECTED"), "came": ("DELIVERED", ""), "back": ("RTO RECEIVED", None),
            "accepted": ("WITH COURIER", "ACCEPTED, NOT PAID YET"), "claim paid": ("LOST WITH COURIER", "PAID")}
    path = write_sheets(tmp_path / "m.xlsx", [("ORDERS", ["ORDER ID", "SKU", "OUR STATUS", "CLAIM STATUS"],
                                              [[o, "SKU1", *s] for o, s in says.items()])])
    raw = myntra([{**way, "STORE ORDER ID": o, "ORDER LINE ID": o} for o in (*says, "not there")])
    rec = recon.reconcile("MYNTRA", raw, TODAY)
    assert set(problems(rec).values()) == {recon.NEVER_CAME} and len(problems(rec)) == 8
    assert recon.still_out(rec, report.with_courier(path)) == 5
    assert problems(rec) == dict.fromkeys(("out", "lost", "not there"), recon.NEVER_CAME) and rec.lines.height == 8


def test_an_ajio_return_only_the_spf_master_knows_is_no_payment_ticket():
    """29 Dec 2026: 4 parcels of August AJIO took back, back with us, in no saved return report: their money back is right."""
    raw = _ajio([{"CUST ORDER NO": o, "OMS STATUS": "Cancel Init", "CREDIT NOTE DEBIT": -1500.0} for o in ("back", "nowhere", "with the customer")])
    sku = raw["SELLER SKU"][0]
    rec = recon.reconcile("AJIO", raw, TODAY, {f"back|{sku}": "Return Received", f"with the customer|{sku}": "Not Picked Up"})
    assert problems(rec) == {"nowhere": "Payment taken back", "with the customer": "Payment taken back"}
    assert rec.lines.filter(pl.col("ORDER ID") == "back")["STATUS"].item() == "RTO"
