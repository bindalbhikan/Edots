"""SJIT / FBM in-transit SPF claims through Myntra's new SJIT tool (25 Nov 2026)."""
from datetime import date, datetime, timedelta
from unittest import mock

from edots.workings.myntra_spf import tickets
from edots.workings.myntra_spf.pipeline import _windows
from edots.workings.portals import myntra as mp

TODAY = date(2026, 11, 25)
HEAD = "core_item_id,order_line_id,type,status,return_created_date,order_rto_date\n"


def _day(days_ago: int) -> str:
    return f"{TODAY - timedelta(days=days_ago)} 10:00:00"


def test_sjit_returns_window_is_the_in_transit_claim_window():
    w = _windows(TODAY)[mp.SJIT_RETURNS_REPORT_ID]
    assert w[0][0] == TODAY - timedelta(days=120) and w[-1][1] == TODAY - timedelta(days=63)
    assert all((b - a).days <= 29 for a, b in w)


def test_sjit_report_jobs_are_matched_as_sjit():
    assert mp.query_for(mp.SJIT_RETURNS_REPORT_ID)["partnerType"] == "SJIT"
    assert mp.query_for(mp.REPORT_ID)["partnerType"] == "PPMP"
    job = {"reportId": 70, "status": "COMPLETED", "createdOn": datetime(2026, 11, 24).timestamp() * 1000,
           "queryParams": {"storeId": "2297", "partnerType": "SJIT", "reportStartDate": "2026-11-01",
                           "reportEndDate": "2026-11-23"}}
    assert mp.job_range(job, 70) == (date(2026, 11, 1), date(2026, 11, 23))
    assert mp.job_range({**job, "queryParams": {**job["queryParams"], "partnerType": "PPMP"}}, 70) is None


def test_candidates_by_age_ticket_and_master(tmp_path):
    (tmp_path / "r.csv").write_text(
        HEAD
        + f"C1,11,Return,Ret Created,{_day(70)},\n"        # due
        + f"C2,12,RTO,RTO Created,1970-01-01 05:30:00,{_day(90)}\n"   # an RTO: its RTO day counts
        + f"C3,13,Return,Ret Created,{_day(30)},\n"        # too young
        + f"C4,14,Return,Ret Created,{_day(250)},\n"       # too old (the GRN window ends at 238 days)
        + f"C5,15,Return,Ret Created,{_day(70)},\n"        # SJIT claim on the item
        + f"C6,16,Return,Ret Created,{_day(70)},\n"        # settled on the master
        + f"C7,18,Return,Ret Delivered,{_day(70)},\n"      # back at the warehouse: not in transit on the master
        + f",17,Return,Ret Created,{_day(70)},\n",         # a PPMP line: no core item id
        encoding="utf-8")
    rows = tickets.sjit_returns(tmp_path)
    assert {r["core_item_id"] for r in rows} == {"C1", "C2", "C3", "C4", "C5", "C6", "C7"}
    moving = {"11", "12", "13", "14", "15", "16"}
    got = tickets.sjit_candidates(rows, TODAY, ticketed={"C5"}, blocked={"16"}, transit=moving)
    assert sorted(r["core_item_id"] for r in got) == ["C1", "C2"]
    c7 = next(r for r in rows if r["core_item_id"] == "C7")
    assert tickets.sjit_reason(c7, TODAY, set(), set(), moving) == tickets.SJIT_NOT_TRANSIT


def test_only_returns_still_in_transit_on_the_master_are_sjit_candidates(tmp_path):
    """26 Nov 2026: 903 SJIT items already delivered back (deliver_to_seller_date, Ret Delivered / Delivered)
    were claimed because the SJIT tool still said SHIPPED. Only master rows still in transit count."""
    path = tmp_path / "m.xlsx"
    _ppmp_master(path)
    transit, blocked = {}, {}
    tickets.candidates(path, TODAY, {}, blocked=blocked, transit=transit)
    assert transit["MAIN"] == {"10", "11", "12"}     # Ret Created rows (account sheet + in-transit sheet)
    assert "19" not in transit["MAIN"]               # SJIT Ret Delivered: back, never claimed


class Portal:
    def __init__(self, items):
        self.items, self.claims = items, []

    def spf_sjit_item(self, core):
        return self.items[core]

    def spf_bulk_claim(self, ids, category, description, model="PPMP", seller=None):
        self.claims.append((list(ids), category, model))
        return 99


GRN_OK = {"inwardDate": f"{date.today() - timedelta(days=200)} 10:00:00"}     # inside Myntra's 180-240 days
ITEMS = {"C1": {"itemStatus": "SHIPPED", **GRN_OK}, "C2": {"itemStatus": "STORED"},
         "C3": {"itemStatus": "SHIPPED", "ticketId": 5, "issueCategory": tickets.SJIT_NOT_SETTLED}}
ROWS = [{"core_item_id": c} for c in ("C1", "C2", "C3")]


def test_only_items_still_out_of_stock_without_a_claim_are_raised():
    portal = Portal(ITEMS)
    lines = tickets.raise_sjit_claims(portal, "MAIN", ROWS, live=True)
    assert portal.claims == [(["C1"], tickets.SJIT_NOT_SETTLED, "SJIT")]
    assert "1 raised (job 99)" in lines[0]


def test_counted_only_when_off():
    portal = Portal(ITEMS)
    lines = tickets.raise_sjit_claims(portal, "MAIN", ROWS, live=False)
    assert portal.claims == [] and "1 due of 3 checked" in lines[0]


def test_an_item_that_cannot_be_checked_is_not_claimed():
    class Broken(Portal):
        def spf_sjit_item(self, core):
            raise RuntimeError("timeout")
    portal = Broken(ITEMS)
    lines = tickets.raise_sjit_claims(portal, "MAIN", ROWS, live=True)
    assert portal.claims == [] and "3 not checked" in lines[0]


def test_bulk_claim_file_has_the_models_column():
    import io

    import polars as pl
    sent = {}

    class Http:
        def put(self, url, data, timeout, headers):
            sent["file"] = data
            return type("R", (), {"status_code": 201})()

    portal = object.__new__(mp.MyntraPortal)
    portal.http, portal.timeout = Http(), 5
    portal.partner_id = lambda: 1

    def call(method, url, **kw):
        if "getUploadToken" in url:
            name = kw["params"]["fileNames"]
            return {name: {"sasUrl": "https://blob/x", "fileNameWithPath": "p/x.xlsx"}}
        sent["body"] = kw["json"]
        return {"jobId": 7}
    portal._call = call
    assert portal.spf_bulk_claim(["1028934", "1028935"], tickets.SJIT_NOT_SETTLED, "d", model="SJIT") == 7
    df = pl.read_excel(io.BytesIO(sent["file"]))
    assert df.columns == ["FactCoreId"] and df["FactCoreId"].to_list() == [1028934, 1028935]
    assert sent["body"]["modelType"] == "SJIT" and sent["body"]["issueCategory"] == tickets.SJIT_NOT_SETTLED
    portal.spf_bulk_claim(["11"], tickets.RNR, "d")
    assert pl.read_excel(io.BytesIO(sent["file"])).columns == ["OrderId"]


def test_results_say_what_happened_to_each_item():
    res = {}
    tickets.raise_sjit_claims(Portal(ITEMS), "MAIN", ROWS, live=True, results=res)
    assert res["C1"]["result"] == tickets.SJIT_RAISED and res["C1"]["job"] == 99
    assert res["C2"]["result"] == tickets.SJIT_BACK and res["C2"]["stock"] == "STORED"
    assert res["C3"]["result"] == tickets.SJIT_CLAIMED


def _ppmp_master(path):
    """A small PPMP master: SUBTOTAL row, headers on row 2, PPMP and SJIT / FBM rows."""
    import xlsxwriter
    head = ["seller_id", "model", "order_line_id", "return_created_date", "RETURN MONTH", "type", "status",
            "AGE (DAYS)", "CLAIM STATUS", "CLAIM TYPE", "FINAL RETURN STATUS", "TICKET ID", "CLAIM TAT", "STATUS",
            "REJECTION REASON", "ORDER AMOUNT", "SPF PAID", "UTR NO"]
    d70, d30 = TODAY - timedelta(days=70), TODAY - timedelta(days=30)
    rows = {"MAIN": [[19170, "PPMP", 10, d70, f"{d70:%Y-%m}", "Return", "Ret Created", 70, "ELIGIBLE", "x", None, None, None, None, None, 500, None, None],
                     [19170, "FBM", 11, d70, f"{d70:%Y-%m}", "Return", "Ret Created", 70, "NON ELIGIBLE", "x", None, None, None, None, None, 800, None, None],
                     [19170, "SJIT", 19, d70, f"{d70:%Y-%m}", "Return", "Ret Delivered", 70, "NON ELIGIBLE", "x", "Return Received", None, None, None, None, 300, None, None]],
            "RETURN IN TRANSIT": [[19170, "FBM", 12, d30, f"{d30:%Y-%m}", "Return", "Ret Created", 30, "NON ELIGIBLE", "x", None, None, None, None, None, 200, None, None, "MAIN"]]}
    wb = xlsxwriter.Workbook(str(path))
    for name, data in rows.items():
        ws = wb.add_worksheet(name)
        h = head + (["ACCOUNT"] if name == "RETURN IN TRANSIT" else [])
        ws.write_row(1, 0, h)
        for r, row in enumerate(data, 2):
            for c, v in enumerate(row):
                if hasattr(v, "year"):
                    ws.write_datetime(r, c, datetime(v.year, v.month, v.day))
                elif v is not None:
                    ws.write(r, c, v)
    wb.close()


def test_sjit_master_like_the_ppmp_master(tmp_path):
    from python_calamine import CalamineWorkbook
    from edots.workings.myntra_spf import sjit_master
    work = tmp_path / "work"
    (work / "sjit" / "MAIN").mkdir(parents=True)
    (work / "sjit" / "MAIN" / "x_SJIT_Customer_Returns_Report_1_2026-08-01_2026-08-30.csv").write_text(
        HEAD + f"C1,11,Return,Ret Created,{_day(70)},\n" + f"C2,12,Return,Ret Created,{_day(30)},\n"
        + f"C3,13,RTO,RTO Created,1970-01-01,{_day(80)}\n", encoding="utf-8")
    ppmp = tmp_path / "ppmp.xlsx"
    _ppmp_master(ppmp)
    sjit = {"MAIN": [{"ticketId": 501, "factCoreId": "C1", "issueCategory": tickets.SJIT_NOT_SETTLED,
                      "status": "PAYMENT_COMPLETED", "createdOn": "2026-11-20T10:00:00", "compensationAmount": 450}]}
    out = {"MAIN": {"reasons": {"C1": tickets.SJIT_CLAIMED, "C2": tickets.SJIT_YOUNG, "C3": ""},
                    "results": {"C3": {"result": tickets.SJIT_DUE, "stock": "SHIPPED", "checked": "25-Nov-2026 10:30"}}}}
    dest = work / sjit_master.SJIT_MASTER
    stats = sjit_master.build(ppmp, work, TODAY, sjit, out, None, dest)
    wb = CalamineWorkbook.from_path(str(dest))
    assert wb.sheet_names == ["SUMMARY", "MAIN", "DBCC", "FMCC", "RETURN IN TRANSIT"]   # owner, 9 Dec 2026
    data = CalamineWorkbook.from_path(str(work / sjit_master.SJIT_DATA))
    assert data.sheet_names == ["TICKETS", "INPUT LOG"]
    main = wb.get_sheet_by_name("MAIN").to_python()
    head = main[1]
    rows = {int(r[head.index("order_line_id")]): dict(zip(head, r)) for r in main[2:]}
    assert set(rows) == {11, 19, 13}                     # no PPMP row; C3 only in the SJIT report: a short row
    assert rows[11]["CLAIM STATUS"] == "CLAIM DONE" and str(rows[11]["TICKET ID"]) == "501"
    assert rows[11]["STATUS"] == "PAYMENT_COMPLETED" and rows[11]["FACT CORE ITEM ID"] == "C1"
    assert rows[19]["CLAIM STATUS"] == "NON ELIGIBLE" and rows[19]["BOT RESULT"] == sjit_master.NO_CORE
    assert rows[13]["CLAIM STATUS"] == "ELIGIBLE" and rows[13]["MYNTRA STOCK"] == "SHIPPED"
    assert main[0][head.index("ORDER AMOUNT")] == 1100   # the SUBTOTAL row's cached total
    transit = wb.get_sheet_by_name("RETURN IN TRANSIT").to_python()
    th = transit[1]
    assert dict(zip(th, transit[2]))["CLAIM STATUS"] == "UPCOMING CLAIM"
    summary = wb.get_sheet_by_name("SUMMARY").to_python()
    grand = next(r for r in summary if r[0] == "ALL")
    sh = summary[0]
    assert grand[sh.index("TOTAL RETURNS")] == 4 and grand[sh.index("CLAIM DONE")] == 1
    assert grand[sh.index("IN TRANSIT")] == 1 and grand[sh.index("RETURN RECEIVED")] == 1
    assert stats["MAIN"]["claims"] == 1 and stats["MAIN"]["eligible"] == 1
    log = data.get_sheet_by_name("INPUT LOG").to_python()
    assert log[1][2] == "2026-08-01"
    # the next run keeps the item ids it learnt, also when the report no longer has them
    again = work / "again.xlsx"
    for f in (work / "sjit" / "MAIN").glob("*"):
        f.unlink()
    sjit_master.build(ppmp, work, TODAY, sjit, {}, dest, again)
    main2 = CalamineWorkbook.from_path(str(again)).get_sheet_by_name("MAIN").to_python()
    rows2 = {int(r[head.index("order_line_id")]): dict(zip(main2[1], r)) for r in main2[2:]}
    assert rows2[11]["FACT CORE ITEM ID"] == "C1" and rows2[13]["MYNTRA STOCK"] == "SHIPPED"


# ---- Myntra's SJIT window: 180-240 days from the GRN (owner, 9 Dec 2026; 819 of 906 rejected "within 180 days")

def _grn(days):
    return {"inwardDate": f"{date.today() - timedelta(days=days)} 21:16:30"}


def test_grn_window_decides_the_claim():
    assert tickets.sjit_grn_reason(tickets.sjit_grn_age(_grn(112), date.today())) == tickets.SJIT_GRN_YOUNG
    assert tickets.sjit_grn_reason(tickets.sjit_grn_age(_grn(181), date.today())) == tickets.SJIT_GRN_YOUNG
    assert tickets.sjit_grn_reason(tickets.sjit_grn_age(_grn(182), date.today())) == ""
    assert tickets.sjit_grn_reason(tickets.sjit_grn_age(_grn(238), date.today())) == ""
    assert tickets.sjit_grn_reason(tickets.sjit_grn_age(_grn(239), date.today())) == tickets.SJIT_GRN_OLD
    assert tickets.sjit_grn_reason(tickets.sjit_grn_age({}, date.today())) == tickets.SJIT_NO_GRN
    assert tickets.sjit_grn_age({"grnDate": "2026-08-06 21:16:30"}, date(2026, 11, 26)) == 112


def test_young_grn_is_not_raised():
    portal = Portal({"C1": {"itemStatus": "SHIPPED", **_grn(120)}})
    res = {}
    lines = tickets.raise_sjit_claims(portal, "MAIN", [r for r in ROWS if r["core_item_id"] == "C1"], live=True, results=res)
    assert portal.claims == [] and res["C1"]["result"] == tickets.SJIT_GRN_YOUNG and "none due" in lines[0]


class TatPortal:
    def __init__(self, claims, stock="SHIPPED"):
        self.claims, self.stock, self.disputed = claims, stock, []

    def spf_claim(self, tid):
        return self.claims[tid]

    def spf_sjit_item(self, core):
        return {"itemStatus": self.stock}

    def spf_dispute(self, claim, comment):
        self.disputed.append((claim["ticketId"], comment))


def _tat_claim(tid, grn_days, **kw):
    return {"ticketId": tid, "status": "REJECT", "validationReason": "Not_Eligible_Type3_TAT_within_180_days",
            "factCoreId": f"F{tid}", "fwTicketId": None, **_grn(grn_days), **kw}


def test_tat_rejection_disputed_once_the_grn_is_old_enough():
    claims = {1: _tat_claim(1, 190), 2: _tat_claim(2, 150), 3: _tat_claim(3, 190, fwTicketId=9),
              4: {**_tat_claim(4, 190), "validationReason": "Not_Eligible_Cx_dint_return_the_item_forward_settled"}}
    portal = TatPortal(claims)
    with mock.patch.object(tickets.time, "sleep"):
        lines = tickets.sjit_tat_disputes(portal, "MAIN", [{"ticketId": t, "status": "REJECT"} for t in claims],
                                          live=True, today=date.today())
    assert [t for t, _ in portal.disputed] == [1]
    assert "190 days ago" in portal.disputed[0][1]
    assert "1 disputed of 1 due" in lines[0] and "1 grn under 182 days" in lines[0]


def test_tat_rejection_back_in_stock_or_disputes_off_is_left():
    portal = TatPortal({1: _tat_claim(1, 190)}, stock="STORED")
    lines = tickets.sjit_tat_disputes(portal, "MAIN", [{"ticketId": 1, "status": "REJECT"}], True, date.today())
    assert portal.disputed == [] and "none due" in lines[0]
    portal = TatPortal({1: _tat_claim(1, 190)})
    lines = tickets.sjit_tat_disputes(portal, "MAIN", [{"ticketId": 1, "status": "REJECT"}], False, date.today())
    assert portal.disputed == [] and "1 due for a dispute (MYNTRA_SPF_DISPUTE is off)" in lines[0]


def test_previous_master_items_stay_candidates(tmp_path, monkeypatch):
    from edots.workings.myntra_spf import sjit_master
    prev = tmp_path / "previous_sjit" / sjit_master.SJIT_MASTER
    prev.parent.mkdir()
    prev.write_bytes(b"x")
    book = {"MAIN": (["FACT CORE ITEM ID", "order_line_id", "return_created_date"],
                     [{"FACT CORE ITEM ID": 102748451790.0, "order_line_id": 11.0, "return_created_date": "2026-07-01"},
                      {"FACT CORE ITEM ID": None, "order_line_id": 12.0, "return_created_date": "2026-07-01"}]),
            sjit_master.TRANSIT_SHEET: (["ACCOUNT", "FACT CORE ITEM ID", "order_line_id", "return_created_date"],
                                        [{"ACCOUNT": "DBCC", "FACT CORE ITEM ID": "C9", "order_line_id": "13",
                                          "return_created_date": "2026-06-01"}])}
    monkeypatch.setattr(sjit_master, "read_book", lambda p: book)
    monkeypatch.setattr("edots.workings.core.drive.agent_folder", lambda *a: None)
    got = sjit_master.previous_items(tmp_path)
    assert [(r["core_item_id"], r["order_line_id"], r["created"]) for r in got["MAIN"]] == [
        ("102748451790", "11", date(2026, 7, 1))]
    assert got["DBCC"][0]["core_item_id"] == "C9"
