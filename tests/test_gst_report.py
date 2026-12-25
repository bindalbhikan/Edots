"""GST, TCS and TDS file (owner, 24 Dec 2026): every portal's month in the owner's layout. All names, numbers and GSTINs are made up."""
import zipfile
from datetime import date
from pathlib import Path
from types import SimpleNamespace

import polars as pl
import pytest
from python_calamine import CalamineWorkbook

from edots.workings.core import daily_reports
from edots.workings.core.xlsx import write_sheets
from edots.workings.gst_report import book, lines, pipeline, sources
from edots.workings.gst_report.lines import RETURN, SALE, SELLERS, Table, read_month

NOV = date(2026, 11, 1)
GJ, KR, OTHER = "24AAAAA0000A1Z5", "29AAAAA0000A1Z5", "24BBBBB0000B1Z5"


def table(kind, rows, file="f.xlsx", sheet=""):
    names = list(dict.fromkeys(k for r in rows for k in r))
    return Table(kind, file, sheet, pl.DataFrame([{n: None if r.get(n) is None else str(r[n]) for n in names} for r in rows], infer_schema_length=None))


def month(*tables, made=None, accounts=("MAIN",)):
    return read_month(NOV, list(tables), made, list(accounts))


def net(m, portal, col="TAXABLE"):
    df = pl.concat(m.lines, how="vertical_relaxed").filter(pl.col("PORTAL") == portal)
    return {k: round(df.filter(pl.col("KIND") == k)[col].sum(), 2) for k in (SALE, RETURN)}


# ------------------------------------------------------------ Flipkart

def fk(event, value, *, state="Kerala", gstin=GJ, igst=5.0, cgst=0.0, day="2026-11-05 10:00:00", b2b=None, order="OD1", qty=1, billing="-"):
    return {"Event Sub Type": event, "Seller GSTIN": f"'{gstin}'", lines.FK_VALUE: value, "Buyer Invoice Date": day, "Item Quantity": qty, "Order ID": order,
            "Customer's Delivery State": state, "Customer's Billing State": billing, "Business GST Number": b2b, "Business Name": "Shop" if b2b else None, "Buyer Invoice ID": "I1",
            "IGST Rate": igst, "CGST Rate": cgst, "SGST Rate (or UTGST as applicable)": cgst, "IGST Amount": value * igst / 100, "CGST Amount": value * cgst / 100,
            "SGST Amount (Or UTGST as applicable)": value * cgst / 100, "TCS IGST Amount": value * 0.005, "TCS CGST Amount": 0, "TCS SGST Amount": 0, "TDS Amount": abs(value) * 0.001}


def cash(kind, value):
    r = fk("", value)
    r.pop("Event Sub Type")
    return {**r, "Document Type": kind, "Taxable Value": value}


def test_flipkart_returns_and_cash_back_are_counted_once_and_b2b_not_again():
    sale = [fk("Sale", 1000), fk("Return", -300), fk("Cancellation", -100), fk("Return Cancellation", 50), fk("Sale", 200, b2b="32CCCCC0000C1Z5")]
    m = month(table("flipkart sales", sale), table("flipkart cash back", [cash("Credit Note", 20), cash("Debit Note", -5)]))
    assert net(m, "FLIPKART") == {SALE: 1270, RETURN: 405}
    assert net(m, "FLIPKART", "QTY") == {SALE: 3, RETURN: 2}                       # the cash back has no pieces
    assert m.b2b.height == 1
    assert [round(t.amount, 3) for t in m.tds] == [round((1270 - 405) * 0.001, 3)]  # its column has no sign


def test_flipkart_state_not_given_is_found_where_it_can_be_and_named_where_not():
    rows = [fk("Sale", 100, state="-", billing="Goa", igst=5), fk("Sale", 100, state="-", b2b="29DDDDD0000D1Z5"),
            fk("Sale", 100, state="-", igst=0, cgst=2.5), fk("Sale", 100, state="-", order="OD9")]
    m = month(table("flipkart sales", rows), table("flipkart cash back", [cash("Credit Note", 0)]))
    assert pl.concat(m.lines)["STATE"].to_list()[:4] == ["Goa", "Karnataka", "Gujarat", "-"]
    assert any("1 lines" in n and "OD9" in n for n in m.notes)


def test_a_file_of_another_month_is_refused_and_the_portal_named():
    m = month(table("flipkart sales", [fk("Sale", 100, day="2026-10-05 10:00:00")], file="OCT.xlsx"))
    assert "OCT.xlsx" in m.refused[0] and "Flipkart Sales Report" in m.missing["FLIPKART"] and not m.lines


# ------------------------------------------------------------ Myntra

def my(day_col, state_col, qty_col, base, *, account="MAIN", gstin=GJ, day="20261105"):
    return {"seller_id": SELLERS[account], "seller_gstin": gstin, day_col: day, state_col: "KL", "base_value": base, "base_amount": base + 10, qty_col: 1, "tax_rate": 5, "igst_rate": 5,
            "tax_amount": base * 0.05, "igst_tcs_amount": (base + 10) * 0.005, "cgst_tcs_amount": 0, "sgst_tcs_amount": 0, "tds_amount": base * 0.01}


def packed(base, **kw):
    return table("myntra packed", [my("order_packed_date", "customer_delivery_state_code", "quantity", base, **kw)], file=f"P{kw.get('account', '')}{base}.csv")


def rto(base, **kw):
    return table("myntra rto", [my("order_cancel_date", "customer_state", "quantity", base, **kw)], file="RTO.csv")


def rt(base, **kw):
    return table("myntra rt", [my("fr_refunded_date", "delivery_state", "Qty", base, **kw)], file="RT.csv")


def test_myntra_tds_is_what_the_payouts_kept_not_the_gstr_files_column():
    pay = table("myntra payments", [{"Seller_Id": SELLERS["MAIN"], "Order_Type": "Forward", "TDS": 1.5}, {"Seller_Id": SELLERS["MAIN"], "Order_Type": "Reverse", "TDS": 0.5}])
    m = month(packed(1000), rto(200), rt(100), pay)
    assert net(m, "MYNTRA") == {SALE: 1000, RETURN: 300} and "MYNTRA" not in m.missing
    assert [t.amount for t in m.tds] == [1.0]
    r = book.tcs_rows(m, *book.of_book(m))[0]
    assert (r["NET TAXABLE"], r["TCS ON"], round(r["TCS BY PORTAL"], 2)) == (700, 690, 3.45)    # on the value with the GTA fee


def test_the_same_download_twice_counts_once_and_a_second_other_file_is_refused():
    m = month(packed(1000), packed(1000), packed(900), rto(1), rt(1))
    assert net(m, "MYNTRA")[SALE] == 1000 and "a second, different GSTR PACKED" in m.refused[0]


def test_the_other_company_has_its_own_workbook_and_its_own_gaps():
    m = month(packed(1000), rto(200), rt(100), packed(50, account="EXIM", gstin=OTHER), accounts=("MAIN", "EXIM"))
    assert m.missing["BINDAL EXIM"] == ["Myntra EXIM GSTR RTO + RT"] and "MYNTRA" not in m.missing
    assert book.of_book(m)[0]["GSTIN"].unique().to_list() == [GJ]
    assert book.of_book(m, "BINDAL EXIM")[0]["TAXABLE"].to_list() == [50]


# ------------------------------------------------------------ AJIO

def aj(invoice, day, price, shipped, ordered=None, sku="J1", order="O1"):
    ordered = ordered or max(shipped, 1)
    return {"FWD Seller Order NO": order, "JioCode": sku, "Seller Invoice No": invoice, "Seller Invoice Date": day, "Order Qty": ordered, "Shipped QTY": shipped, "Base Price": price,
            "CGST_PERCENTAGE": 2.5, "SGST_PERCENTAGE": 2.5, "IGST_PERCENTAGE": 0, "CGST_AMOUNT": price * ordered * 0.025, "SGST_AMOUNT": price * ordered * 0.025, "IGST_AMOUNT": 0,
            "Total Value": price * ordered * 1.05, "Cust Invoice No": "AF26GJ001"}


def cn(number, made, value, order="R1"):
    return {"RETURN ORDER NUMBER": order, "JioCode": "J1", "Credit Note Number": number, "FWD B2B INVOICE No": "A1", "Credit Note Generation Date": made, "Return QTY": 1,
            "Credit Note Value": value * 1.05, "Credit Note Tax Value": value * 0.05, "Credit Note Pre Tax Value": value, "CGST PERCENTAGE": 2.5, "SGST PERCENTAGE": 2.5, "IGST PERCENTAGE": 0,
            "CGST AMOUNT": value * 0.025, "SGST AMOUNT": value * 0.025, "IGST AMOUNT": 0}


def test_ajio_sale_is_what_was_shipped_on_the_months_invoices():
    october = [aj("A0", "2026-10-31", 500, 1), aj("A1", "2026-11-01", 100, 0)]                              # A1 not shipped yet when October's report was made
    november = [aj("A1", "2026-11-01", 100, 2), aj("A2", "2026-11-09", 70, 1), aj("A2", "2026-11-09", 70, 1), aj("A3", "2026-11-10", 90, 0, 1, order="O3"), aj("A4", "2026-12-01", 5, 1)]
    m = month(table("ajio orders", october), table("ajio orders", november), table("ajio returns", [cn("C1", "2026-11-20", 40)]))
    assert net(m, "AJIO")[SALE] == 340 and net(m, "AJIO", "QTY")[SALE] == 4                                 # two equal lines of one report are two pieces
    assert set(pl.concat(m.lines, how="vertical_relaxed")["STATE"]) == {"Gujarat"}                           # from AJIO's invoice number, AF26GJ...
    assert any("1 invoices of the month with nothing shipped" in n for n in m.notes)


def test_an_ajio_invoice_shipped_after_the_months_report_was_saved_is_a_sale():
    m = month(table("ajio orders", [aj("A1", "2026-11-01", 100, 1), aj("A2", "2026-11-30", 200, 0)]), table("ajio orders", [aj("A2", "2026-11-30", 200, 1)]),
              table("ajio returns", [cn("C1", "2026-11-20", 40)]))
    assert net(m, "AJIO")[SALE] == 300


def test_ajio_return_goes_by_the_credit_notes_day_over_every_report():
    old = [cn("", "", 40), cn("C2", "2026-11-02", 60, "R2"), cn("C0", "2026-10-30", 10, "R0")]              # R1 has no credit note yet in the older report
    new = [cn("C1", "2026-11-20", 40), cn("C2", "2026-11-02", 60, "R2"), cn("C9", "2026-12-01", 99, "R9")]
    m = month(table("ajio orders", [aj("A1", "2026-11-01", 100, 1)]), table("ajio returns", old), table("ajio returns", new))
    assert net(m, "AJIO")[RETURN] == 100 and m.ajio_return["Credit Note Number"].to_list() == ["C2", "C1"]


# ------------------------------------------------------------ the rest

def test_nykaa_needs_both_halves_and_counts_lines_with_tcs():
    def ny(tcs, value):
        return {"FinalStatus": "x", "base_value": value, "TCS": tcs, "Child Vendor GST": GJ, "order_shipping_state": "Goa", "tax_percent": 5, "Quantity": 1, "tax_amount": value * 0.05, "igst": 5}
    m = month(table("nykaa orders", [ny(0.5, 100), ny(-0.1, 20), ny(0, 999)], file="a.xlsb", sheet="NOVEMBER_1_TO_15"))
    assert net(m, "NYKAA") == {SALE: 100, RETURN: 20} and m.missing["NYKAA"] == ["Nykaa file, 16 to the end"]


def test_a_transfer_inside_one_gstin_is_no_invoice_and_an_early_movement_file_is_not_the_whole_month():
    def stn(to, day="2026-11-02", number="N1"):
        return {"stn_id": 1, "src_gst_number": GJ, "dest_gst_number": to, "invoice_number": number, "invoice_creation_date": day, "list_price": 100, "landed_price": 105,
                "irn": None, "item_id": number, "source_warehouse_name": "W1", "destination_warehouse_name": "W2"}
    m = month(table("sjit stn", [stn(KR), stn(GJ, number="N2"), stn(KR, "2026-10-30", "N3")]), made=date(2026, 11, 4))
    moved = book.moves(m)
    assert moved["INVOICE"].to_list() == ["N1"] and moved["TAXABLE"].sum() == 100 and round(moved["IGST"].sum(), 2) == 5
    assert "after 04 Nov" in m.missing["SJIT"][0]
    assert "SJIT" not in month(table("sjit stn", [stn(KR)]), made=date(2026, 12, 3)).missing


def test_a_portal_without_a_file_has_no_figures_never_0():
    m = month(packed(1000), rto(200), rt(100))
    got = {r["portal"]: r for r in pipeline.board(m, [])["portals"]}
    assert got["MYNTRA"]["net"] == 700 and got["MYNTRA"]["complete"]
    assert not got["MEESHO"]["file"] and got["MEESHO"]["net"] is None and got["MEESHO"]["tcs"] is None
    text = pipeline.message(pipeline.board(m, []), NOV)
    assert "Meesho</b>" not in text and "• Meesho tcs_sales" in text and "INPUT/NOV-26" in text and "without what is missing" in text


def test_rupees_are_grouped_the_indian_way():
    assert [pipeline.rupees(v) for v in (0, 999, 1000, 1234567.4, -100000, None)] == ["₹0", "₹999", "₹1,000", "₹12,34,567", "-₹1,00,000", "—"]


def test_a_file_is_known_by_its_columns_also_inside_a_zip(tmp_path):
    csv = "stn_id,src_gst_number,dest_gst_number,invoice_number\n1,a,b,c\n"
    with zipfile.ZipFile(tmp_path / "any name.zip", "w") as z:
        z.writestr("../../evil.csv", csv)
        z.writestr("readme.txt", "x")
    work = tmp_path / "w"
    work.mkdir()
    found = lines.read_file(tmp_path / "any name.zip", work)
    assert [(t.kind, t.file) for t in found] == [("sjit stn", "any name.zip")] and not (tmp_path.parent / "evil.csv").exists()
    (tmp_path / "other.csv").write_text("a,b\n1,2\n")
    assert lines.read_file(tmp_path / "other.csv", work) == []


@pytest.mark.parametrize("name, yes", [("NOV-26", True), ("NOVEMBER-26", True), ("Nov 2026", True), ("NOV-25", False), ("NOVA-26", False), ("DEC-26", False), ("SJIT", False)])
def test_the_months_hand_folder(name, yes):
    assert sources.is_month_folder(name, NOV) is yes
    assert sources.is_month_folder("JULY-26", date(2026, 7, 1)) and sources.is_month_folder("SEPT-26", date(2026, 9, 1))


class Folder:
    FOLDER = "application/vnd.google-apps.folder"
    http = None

    def __init__(self, files):
        self.files, self.got = files, []

    def children(self):
        return {n: {"id": n, "mimeType": self.FOLDER if isinstance(f, Folder) else "x"} for n, f in self.files.items()}

    def download(self, name, dest):
        self.got.append(name)
        dest.write_text(self.files[name])
        return dest


def test_the_files_of_the_month_from_drive_oldest_first(monkeypatch, tmp_path):
    sjit = Folder({f"2026-{d}_x_STN_Movement.zip": "z" for d in ("10-31", "11-04", "12-01", "12-03", "12-05")} | {"notes.txt": "n"})
    hand = Folder({"NOV-26": Folder({"b.csv": "b", "a.csv": "a"}), "OCT-26": Folder({"old.csv": "o"}), "SJIT": sjit})

    def drive(folder_id, _http=None):
        return hand.files[folder_id]
    drive.FOLDER = Folder.FOLDER
    monkeypatch.setattr(sources, "DriveFolder", drive)
    monkeypatch.setattr(sources, "input_folder", lambda: hand)
    have = {("AJIO", 10, "sale"), ("AJIO", 11, "sale"), ("AJIO", 10, "return"), ("MYNTRA", 11, "payment")}
    monkeypatch.setattr(sources.pr, "load", lambda portal, m, kind, dest, account="": [Path(sources.pr.file_name(portal, m, kind, account))] if (portal, m.month, kind) in have else [])
    saved = daily_reports.Saved
    monkeypatch.setattr(sources.daily_reports, "read", lambda *_a: daily_reports.Read([saved(Path("new"), date(2026, 11, 20), date(2026, 12, 9)), saved(Path("older"), date(2026, 11, 2), date(2026, 11, 25))],
                                                                                     [date(2026, 10, 5), date(2026, 11, 1)]))
    f = sources.from_drive(NOV, date(2026, 11, 30), date(2026, 12, 9), tmp_path)
    names = [p.name for p in f.paths]
    assert names[:2] == ["a.csv", "b.csv"] and names.index("AJIO ORDER REPORT OCT-26.xlsx") < names.index("AJIO ORDER REPORT NOV-26.xlsx")
    assert names.index("AJIO RETURN REPORT OCT-26.xlsx") < names.index("older") < names.index("new")
    # the morning's order reports too, after the month's own: an invoice can ship after that one was saved
    assert names.count("new") == 2 and names.index("AJIO ORDER REPORT NOV-26.xlsx") < names.index("new")
    assert sorted(sjit.got) == [f"2026-{d}_x_STN_Movement.zip" for d in ("12-01", "12-03", "12-05")] and f.sjit_made == date(2026, 12, 5)
    assert f.folder == "NOV-26" and f.by_hand == ["a.csv", "b.csv"]
    assert f.gaps == {"FLIPKART": ["FLIPKART SALES REPORT NOV-26"], "AJIO": ["AJIO returns created 01 Nov to 01 Nov"]}      # October's return report is there


def files(tmp_path, gstin=GJ):
    d = tmp_path / "in"
    d.mkdir(exist_ok=True)
    for i, t in enumerate((packed(1000), rto(200, gstin=gstin), rt(100))):
        extra = {"base_amount": "1"} if "base_amount" not in t.df.columns else {}
        write_sheets(d / f"{i}.xlsx", [("S", [*t.df.columns, *extra], [list(r) for r in t.df.rows()])])
    (d / "what is this.txt").write_text("x")
    return d


def test_the_run_from_a_folder_to_the_workbook(monkeypatch, tmp_path):
    monkeypatch.setattr(pipeline, "output_dir", lambda _bot: tmp_path / "out")
    sent = []
    monkeypatch.setattr(pipeline.telegram, "send", lambda text: sent.append(text))
    args = SimpleNamespace(month="2026-11", folder=str(files(tmp_path)), no_upload=True, no_telegram=True)
    assert pipeline.run(args) == 0 and not sent
    with CalamineWorkbook.from_path(str(tmp_path / "out" / "GST REPORT NOV-26.xlsx")) as wb:
        sheets = {n: wb.get_sheet_by_name(n).to_python() for n in wb.sheet_names}
    assert list(sheets) == ["SUMMARY", "TCS TDS", "NOTES", "MYNTRA_GJ"]
    rows = {r[0]: r for r in sheets["SUMMARY"]}
    assert rows["MYNTRA"][1:7] == [1, 1000, 2, 300, -1, 700] and rows["MEESHO"][1] == "—" and "NO FILE" in str(rows["MEESHO"][-1]) and rows["TOTAL"][6] == 700
    assert any("what is this.txt" in r[0] for r in sheets["NOTES"])
    assert ["MYNTRA", "MAIN"] in [r[:2] for r in sheets["TCS TDS"]] and all(c == c.strip() for r in sheets["TCS TDS"] for c in r if isinstance(c, str))


def test_two_companies_in_one_workbook_stop_the_run(monkeypatch, tmp_path):
    monkeypatch.setattr(pipeline, "output_dir", lambda _bot: tmp_path / "out")
    args = SimpleNamespace(month="2026-11", folder=str(files(tmp_path, gstin=OTHER)), no_upload=True, no_telegram=True)
    with pytest.raises(RuntimeError, match="2 companies"):
        pipeline.run(args)
    assert not (tmp_path / "out" / "GST REPORT NOV-26.xlsx").exists()


def test_a_month_that_is_not_over_is_refused():
    with pytest.raises(ValueError, match="not over"):
        pipeline.run(SimpleNamespace(month=f"{date.today():%Y-%m}", folder="x", no_upload=True, no_telegram=True))
