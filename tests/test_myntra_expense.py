from datetime import date

from edots.workings.myntra_expense.pipeline import doc_row, months_of, pdf_amounts, summary_rows, unique

MYNTRA = """HSN/SAC Code Description Qty Unit Price
Total 4.0 Rs
49161.87 Rs 49161.87 Rs 8849.13 Rs 0.00 Rs 0.00 Rs 58011.00
Amount in Words Rupees : Fifty Eight Thousand Eleven Rupees and One Paisa Only."""
# the return pickup invoices leave the IGST cell an unfilled template
FLIPKART = """
Total 1.0 Rs 5166.00 Rs 5166.00
Rs
${numberTool.
format
("0.00",$data.igstTaxAmount)
}
Rs 129.15 Rs 129.15 Rs 5424.30
Amount in Words Rupees : Five Thousand"""


def test_months():
    assert months_of("", date(2026, 12, 7)) == ["2026-11"]
    assert months_of("", date(2027, 1, 7)) == ["2026-12"]
    assert months_of("2026-11:2027-01,2026-09", date(2026, 12, 7)) == ["2026-09", "2026-11", "2026-12", "2027-01"]


def test_pdf_amounts():
    assert pdf_amounts("x\n" + MYNTRA) == (49161.87, 8849.13, 58011.0)
    assert pdf_amounts("x\n" + FLIPKART) == (5166.0, 258.3, 5424.3)
    assert pdf_amounts("no total here") is None


def _inv(no, kind, amount, service="LOGISTICS"):
    return {"invoiceNumber": no, "documentType": kind, "totalAmount": amount, "invoiceDate": "2026-11-28T00:00:00.000+05:30",
            "serviceType": service, "invoiceSubType": service, "originalInvoiceNumber": None}


def test_credit_note_takes_away_and_pdf_total_beats_portal():
    checks = []
    inv = doc_row("MAIN", "2026-11", _inv("IN1", "marketPlaceSellerInvoice", 118.0), "a.pdf", (100.0, 18.0, 118.0), checks)
    cn = doc_row("MAIN", "2026-11", _inv("CN1", "marketPlaceSellerCreditNote", 50.0), "a.pdf", (50.0, 9.0, 59.0), checks)
    rvp = doc_row("MAIN", "2026-11", _inv("RV1", "rvpSellerInvoice", 10.0), "a.pdf", None, checks)
    assert cn["EXPENSE"] == -59.0 and cn["EXPENSE GST"] == -9.0 and cn["PORTAL AMOUNT"] == 50.0
    assert rvp["DOCUMENT"] == "INVOICE" and rvp["EXPENSE"] == 10.0
    assert {inv["DOCUMENT"], cn["DOCUMENT"]} == {"INVOICE", "CREDIT NOTE"}
    assert any("CN1" in c and "PDF used" in c for c in checks)
    head, rows = summary_rows([inv, cn, rvp])
    assert head == ["MONTH", "ACCOUNT", "LOGISTICS", "TOTAL EXPENSE", "TAXABLE", "GST", "DOCUMENTS"]
    assert rows[0] == ["2026-11", "MAIN", 69.0, 69.0, None, None, 3]
    assert rows[-1][:2] == ["YEAR", "ALL"]


def test_unread_pdf_leaves_tax_empty_not_short():
    a = doc_row("DBCC", "2026-11", _inv("IN1", "marketPlaceSellerInvoice", 118.0), "a.pdf", (100.0, 18.0, 118.0), [])
    b = doc_row("DBCC", "2026-11", _inv("IN2", "marketPlaceSellerInvoice", 50.0), "a.pdf", None, [])
    _, rows = summary_rows([a, b])
    assert rows[0][2:] == [168.0, 168.0, None, None, 2]


def test_an_invoice_listed_twice_is_taken_once():
    checks = []
    docs = unique([_inv("IN1", "marketPlaceSellerInvoice", 1.0), _inv("IN1", "marketPlaceSellerInvoice", 1.0),
                   _inv("CN1", "marketPlaceSellerCreditNote", 1.0)], "MAIN", checks)
    assert [d["invoiceNumber"] for d in docs] == ["IN1", "CN1"]
    assert checks == ["MAIN IN1: the portal listed it twice - taken once"]


def test_old_workbook_keeps_only_invoice_cn_dn(tmp_path):
    from edots.workings.myntra_expense.pipeline import read_year, write_year
    rows = [doc_row("MAIN", "2026-11", _inv(n, t, 10.0), "a.pdf", None, [])
            for n, t in (("IN1", "marketPlaceSellerInvoice"), ("CN1", "marketPlaceSellerCreditNote"))]
    old = dict(rows[0], **{"INVOICE NO": "RV1", "DOCUMENT": "RETURN PICKUP INVOICE"})
    vouchers = [dict(rows[0], **{"INVOICE NO": f"V{i}", "DOCUMENT": k, "EXPENSE": 0.0})
                for i, k in enumerate(("mpSellerReceiptVoucher", "mpSellerRefundVoucher"))]
    path = write_year(tmp_path / "y.xlsx", rows + [old] + vouchers)
    back = read_year(path)
    assert sorted((d["INVOICE NO"], d["DOCUMENT"]) for d in back) == [
        ("CN1", "CREDIT NOTE"), ("IN1", "INVOICE"), ("RV1", "INVOICE")]
