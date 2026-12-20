"""The Python portal clients' own requests on made-up answers, as the golden of the Rust clients' dry run
(rust/fixtures/golden/wire/<client>.json; rust/docs/wire.md).

    python rust/tools/golden_wire.py [client ...]      (from the repo root; also run by rust/tools/golden.py)

Each case runs the production Python client (ultron.workings.portals.*) with httpx's transport replaced: every hop
of every request (method, URL with its query, headers with the cookies sent, body) is written down and answered from
the case's made-up answers. Nothing goes on the network. The Rust test (crates/ultron-portals/tests/wire_parity.rs)
runs the Rust client on a replay of these answers: each request it builds must equal Python's, it must make no other
call and miss none, and each step must return what Python returned.
"""
from __future__ import annotations

import base64
import io
import json
import os
import re
import sys
import zipfile
from collections.abc import Callable
from datetime import date
from pathlib import Path
from urllib.parse import parse_qsl, unquote, urlsplit

import httpx

RUST = Path(__file__).resolve().parents[1]
OUT = RUST / "fixtures" / "golden" / "wire"

Route = Callable[[httpx.Request], tuple[int, list[tuple[str, str]], bytes]]


def b64(data: bytes) -> str:
    return base64.b64encode(data).decode()


def body_of(request: httpx.Request) -> object:
    """The request body as rust/crates/ultron-core/src/wire.rs `body_json` writes it."""
    data = request.read()
    kind = request.headers.get("content-type", "")
    if not data:
        return None
    if kind.startswith("application/x-www-form-urlencoded"):
        return {"form": [list(p) for p in parse_qsl(data.decode(), keep_blank_values=True)]}
    if "json" in kind:
        return {"json": json.loads(data)}
    if kind.startswith("multipart/form-data"):
        boundary = kind.split("boundary=", 1)[1].encode()
        parts = []
        for chunk in data.split(b"--" + boundary)[1:-1]:
            chunk = chunk.removeprefix(b"\r\n").removesuffix(b"\r\n")    # the part's own line breaks, not its data's
            head, _, payload = chunk.partition(b"\r\n\r\n")
            heads = dict(line.split(": ", 1) for line in head.decode().split("\r\n"))
            disp = dict(p.strip().split("=", 1) for p in heads["Content-Disposition"].split(";")[1:])
            parts.append({"name": disp["name"].strip('"'),
                          "filename": disp["filename"].strip('"') if "filename" in disp else None,
                          "content_type": heads.get("Content-Type"), "b64": b64(payload)})
        return {"multipart": parts}
    return {"raw_b64": b64(data)}


class Recorder:
    """httpx's transport replaced: each request recorded and answered by `route`."""

    def __init__(self, route: Route):
        self.route, self.calls = route, []

    def __enter__(self):
        self.real = httpx.HTTPTransport.handle_request
        recorder = self

        def handle(_transport, request: httpx.Request) -> httpx.Response:
            status, headers, body = recorder.route(request)
            sent = {k.lower(): v for k, v in request.headers.items()}
            if sent.get("content-type", "").startswith("multipart/"):
                sent["content-type"] = sent["content-type"].split(";")[0]      # the boundary is new every time
            recorder.calls.append({"method": request.method, "url": str(request.url), "headers": sent,
                                   "body": body_of(request),
                                   "answer": {"status": status, "url": str(request.url),
                                              "headers": [list(h) for h in headers], "body_b64": b64(body)}})
            return httpx.Response(status, headers=headers, content=body, request=request)

        def urlopen(req, timeout=None):              # urllib's calls (the Myntra Seller API): recorded the same way
            import io
            import urllib.error
            import urllib.request
            if not isinstance(req, urllib.request.Request):
                req = urllib.request.Request(req)
            sent = {k.lower(): v for k, v in req.header_items()}
            request = httpx.Request(req.get_method(), req.full_url, headers=sent, content=req.data or b"")
            status, headers, body = recorder.route(request)
            recorder.calls.append({"method": request.method, "url": str(request.url), "headers": sent,
                                   "body": body_of(request),
                                   "answer": {"status": status, "url": str(request.url),
                                              "headers": [list(h) for h in headers], "body_b64": b64(body)}})
            if status >= 400:
                raise urllib.error.HTTPError(req.full_url, status, "error", dict(headers), io.BytesIO(body))  # type: ignore[arg-type]

            class Answer(io.BytesIO):
                def __enter__(self):
                    return self

                def __exit__(self, *exc):
                    return False

            return Answer(body)

        import urllib.request
        self.real_urlopen = urllib.request.urlopen
        urllib.request.urlopen = urlopen  # type: ignore[assignment]
        httpx.HTTPTransport.handle_request = handle  # type: ignore[method-assign]
        return self

    def __exit__(self, *exc):
        import urllib.request
        urllib.request.urlopen = self.real_urlopen  # type: ignore[assignment]
        httpx.HTTPTransport.handle_request = self.real  # type: ignore[method-assign]


def result(value: object) -> object:
    """A step's return value as JSON: bytes as {"b64"}, tuples and generators as lists, dates as text."""
    if isinstance(value, bytes):
        return {"b64": b64(value)}
    if isinstance(value, date):
        return value.isoformat()
    if isinstance(value, dict):
        return {str(k): result(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)) or hasattr(value, "__next__"):
        return [result(v) for v in value]  # type: ignore[union-attr]
    return value


def step(results: list, name: str, fn: Callable[[], object]) -> None:
    try:
        results.append({"step": name, "result": result(fn())})
    except Exception as exc:                     # the error is the answer: Rust must fail the same way
        results.append({"step": name, "error": str(exc)})


def save(name: str, calls: list, results: list, settings: dict) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{name}.json").write_text(json.dumps({"settings": settings, "calls": calls, "results": results},
                                                 ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                                      encoding="utf-8")


def answer(status: int = 200, body: object = b"", headers: list[tuple[str, str]] | None = None):
    """(status, headers, bytes): a dict or list as JSON."""
    head = list(headers or [])
    if isinstance(body, (dict, list)):
        body = json.dumps(body).encode()
        head.append(("content-type", "application/json"))
    elif isinstance(body, str):
        body = body.encode()
        head.append(("content-type", "text/html; charset=utf-8"))
    return status, head, body


XLSX = b"PK\x03\x04made-up workbook"
SHEET = [("content-type", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")]

# ------------------------------------------------------------------------------------------------------ AJIO

AJIO_SETTINGS = {"AJIO_POB_IDS": "POB1,POB2", "AJIO_STORE_NAMES": "POB1=Made Up Store,POB2=Second Store",
                 "AJIO_SAP_ID": "SAP9", "AJIO_CONTACT_NO": "9000000000"}

LOGIN_PAGE = """<html><body><form id="loginForm" method="post" action="/login.do?state=st1">
<input type="hidden" name="csrf" value="tok 1/+"> <input type="hidden" name="state" value="st1">
<input type="text" name="username"></form></body></html>"""


def ajio_route() -> Route:
    seen: dict[str, int] = {}

    def route(r: httpx.Request):
        u = urlsplit(str(r.url))
        key = f"{r.method} {u.netloc}{u.path}"
        q = dict(parse_qsl(u.query))
        n = seen[key] = seen.get(key, 0) + 1
        if u.netloc == "sellers.relianceretail.com":
            if r.method == "GET":
                return answer(200, LOGIN_PAGE, [("set-cookie", "JSESSIONID=r1; Path=/; HttpOnly")])
            return answer(302, "", [("location", "https://seller.ajio.com/malekith/auth/callback?code=c1&state=st1"),
                                    ("set-cookie", "RRSSO=x2; Path=/; Secure")])
        p = u.path
        if p == "/vmsui/":
            return answer(200, "<html>vms</html>", [("set-cookie", "bff_pre=1; Path=/")] if n == 1 else [])
        if p == "/malekith/auth/login":
            return answer(302, "", [("location", "https://sellers.relianceretail.com/oauth/authorize?client=ajio&state=st1")])
        if p == "/malekith/auth/callback":
            return answer(302, "", [("location", "/vmsui/"), ("set-cookie", "bff_session=s1; Path=/; Secure; HttpOnly")])
        if p == "/malekith/auth/me":
            return answer(200, {"authenticated": True, "data": {"id": "SELLER9"}})
        if p.endswith("/report/download"):
            kind = p.split("/")[-3]
            if kind == "credit_note" or (kind == "order" and q["from"] == "2026-12-06"):
                return answer(404, {"message": "No records found"})
            if kind == "rtv" and q["from"] == "2026-12-01" and n == 2:
                return answer(502, "<html>Bad gateway</html>")
            return answer(200, XLSX + q["from"].encode(), SHEET)
        if p == "/malekith/api/inventory/AJIO":
            page = int(q["page"])
            content = [[{"jioCode": "J1", "ean": "E1"}, {"jioCode": "J2", "ean": "E2"}], [{"jioCode": "J3", "ean": "E3"}]]
            return answer(200, {"result": {"content": content[page], "totalElements": 3, "last": page == 1}})
        if p == "/malekith/schmidt/v1/batch":
            def job(jid, brand, name, status, file=None):
                return {"id": jid, "status": status, "createdDate": "2099-12-31T00:00:00",
                        "batchInputs": {"stringInputMap": {"brandId": brand, "brand": name, "ean": "",
                                                           "catalogueStatus": "", "status": "ACTIVE", "brickId": ""}},
                        "result": {"success": {"resourceId": file}} if file else None}
            jobs = [[job("J1", "B1", "Brand One", "PROCESSING"), job("OLD", "B2", "Brand Two", "FAILED")],
                    [job("J1", "B1", "Brand One", "COMPLETED", "R1"), job("J2", "B2", "Brand Two", "PROCESSING")],
                    [job("J1", "B1", "Brand One", "COMPLETED", "R1"), job("J2", "B2", "Brand Two", "COMPLETED", "R2")]]
            return answer(200, {"result": {"content": jobs[min(n, 3) - 1]}})
        if p == "/malekith/schmidt/v1/batch/create-n-initiate":
            return answer(201, {"result": {"id": "J2", "status": "INITIALIZED"}})
        if p.startswith("/malekith/lockjaw/v1/resources/"):
            return answer(200, XLSX + p[-2:].encode(), SHEET)
        if p == "/malekith/castellan/api/v1/tickets" and r.method == "GET":
            rows = [[{"ticketId": "T1", "status": "OPEN", "ticketType": "SPF", "orderId": "O1", "createdDate": "2026-12-02"},
                     {"ticketId": "T2", "status": "RESOLVED", "ticketType": "GENERAL", "orderId": "O2",
                      "subCategory": "PICKUP", "createdDate": "2026-12-03"}],
                    [{"ticketId": "T3", "status": "OPEN", "ticketType": "SPF", "orderId": "O3", "createdDate": "2026-12-04"}]]
            return answer(200, {"result": rows[int(q["page"])], "page": {"totalPages": 2}})
        if p == "/malekith/castellan/api/v1/tickets/T1":
            return answer(200, {"result": {"ticketId": "T1", "status": "OPEN", "ticketType": "SPF", "createdDate": "x",
                                           "comments": [{"content": "<p>Please&nbsp;CHECK  again</p>"}]}})
        if p == "/malekith/castellan/api/v1/tickets/T2":
            return answer(404, {"message": "no"})
        if p == "/malekith/castellan/api/v1/tickets/T5":
            return answer(200, {"result": {"ticketId": "T5", "status": "OPEN", "ticketType": "SPF", "createdDate": "x",
                                           "comments": [], "orderDetails": {"returnItemId": "RI1", "jioCode": "JIO1"}}})
        if p == "/malekith/castellan/api/v1/tickets/T1/comment":
            return answer(500, "<html>error</html>")
        if p.endswith("/comment"):
            return answer(200, {"result": {"id": "C9"}})
        if p.endswith("/attachments"):
            return answer(201, {"result": {"attachments": [{"name": "proof.jpg"}]}})
        if p == "/malekith/castellan/api/v1/tickets/return-order/RO1":
            return answer(404, {"message": "none"})
        if p == "/malekith/castellan/api/v1/tickets/return-order/RO2":
            return answer(200, {"result": [{"ticketId": "T5"}]})
        if p == "/malekith/gamora/vms/v1/return-orders/RO2":
            return answer(200, {"result": RETURN_ORDER})
        if p == "/malekith/castellan/api/v1/tickets/spf":
            return answer(200, {"result": {"ticketId": "T9"}}) if n == 1 else answer(504, "<html>timeout</html>")
        if p == "/malekith/castellan/api/v1/tickets" and r.method == "POST":
            return answer(201, {"result": {"ticketId": "T10"}})
        return answer(599, f"no made-up answer for {r.method} {r.url}")

    return route


RETURN_ORDER = {"returnOrderId": "RO2", "orderId": "O7", "salesOrderId": "SO7", "forwardPONumber": "PO7",
                "forwardShipmentId": "FS7", "forwardInvoiceNumber": "INV7", "forwardAwbNumber": "AWB7",
                "trackingNumber": "RAWB7", "returnShipmentId": "RS7", "returnCarrier": "Courier A",
                "forwardCarrier": "Courier B", "returnType": "CUSTOMER_RETURN", "returnDate": "2026-12-01",
                "returnOrderItems": [{"returnItemId": "RI1", "returnQuantity": 1, "fwdInvoiceBasePrice": 499.5,
                                      "product": {"productDescription": "Made up kurta", "itemCode": "JIO1",
                                                  "eanCode": "EAN1", "sellerSkuId": "SKU-1"}}]}


def ajio() -> None:
    os.environ.update(AJIO_SETTINGS)
    from ultron.workings.portals import ajio as a
    a.time.sleep = lambda s: None                # type: ignore[attr-defined]  # retries and polling: no wait
    results: list = []
    with Recorder(ajio_route()) as rec:
        c = a.AjioClient("seller@example.com", "made-up password")
        step(results, "login", c.login)
        step(results, "rtv_reports", lambda: list(c.rtv_reports(date(2026, 11, 1), date(2026, 12, 10), days=30)))
        step(results, "credit_note_reports", lambda: list(c.credit_note_reports(date(2026, 12, 1), date(2026, 12, 9), days=7)))
        step(results, "order_report", lambda: c.order_report(date(2026, 12, 1), date(2026, 12, 5)))
        step(results, "order_report_empty", lambda: c.order_report(date(2026, 12, 6), date(2026, 12, 7)))
        step(results, "listings", lambda: c.listings(size=2))
        step(results, "inventory_exports", lambda: c.inventory_exports({"B1": "Brand One", "B2": "Brand Two"}))
        step(results, "ticket_list", lambda: c.ticket_list(date(2026, 12, 1), date(2026, 12, 14), size=2))
        step(results, "ticket_details", lambda: c.ticket_details(["T1", "T2"], workers=1))
        step(results, "comment_lost", lambda: c.comment("T1", "please check again"))
        step(results, "comment", lambda: c.comment("T3", "Hello"))
        step(results, "attach", lambda: c.attach("T3", "proof.jpg", b"\xff\xd8made-up", "image/jpeg"))
        step(results, "tickets_for_return", lambda: c.tickets_for_return("RO1"))
        step(results, "return_order", lambda: c.return_order("RO2", "POB2"))
        ro = RETURN_ORDER
        spf = a.spf_payload(ro, ro["returnOrderItems"][0], "SHORT_QUANTITY", "Made up", "POB2", "seller@example.com")
        step(results, "spf_payload", lambda: spf)
        step(results, "create_spf", lambda: c.create_spf(spf))
        step(results, "create_spf_lost", lambda: c.create_spf(spf))
        pick = a.pickup_payload("O8", "Pickup not done", "Made up", "POB1", "seller@example.com")
        step(results, "pickup_payload", lambda: pick)
        step(results, "create_ticket", lambda: c.create_ticket(pick))
    save("ajio", rec.calls, results, AJIO_SETTINGS)


# ------------------------------------------------------------------------------------------------------ ERP

ERP_SETTINGS = {"ERP_API_URL": "https://erp.example.com/api/", "ERP_COMPANY_ID": "11", "ERP_COMPANY_YEAR_ID": "12",
                "ERP_BRANCH_ID": "13"}

GRN_SQL = ('SELECT * FROM (SELECT ISNULL("VOUCHER_NO",0) AS column_51_1, convert(date, "TRANS_DATE") AS column_51_2, '
           '"STOCK_TYPE" AS column_51_3, BARCODE AS column_51_4, ISNULL("SKU_CODE", N) AS column_51_5, '
           '"BRAND_NAME" AS column_51_6, sum("QTY_PIECES") AS column_51_7, "TRANS_REMARK" AS column_51_8, '
           '"ORDER_PORTAL_NAME" AS column_51_9, "ORDER_TRACKING_ID" AS column_51_10, "ORDER_FIRM_NAME" AS column_51_11, '
           '"ORDER_ITEM_ID" AS column_51_12, "EXTRA" AS column_51_13) t')
DISPATCH_SQL = ('SELECT x FROM ("VOUCHER_NO" AS column_62_1, "TRANS_DATE" AS column_62_2, "ORDER_ID" AS column_62_3, '
                '"CREATED_BY" AS column_62_4, "CREATED_DATE" AS column_62_5, "SKU_CODE" AS column_62_6, '
                '"ORDER_PORTAL_NAME" AS column_62_7, "BARCODE" AS column_62_8)')


def erp_route() -> Route:
    seen: dict[str, int] = {}

    def route(r: httpx.Request):
        u = urlsplit(str(r.url))
        q = dict(parse_qsl(u.query))
        key = f"{u.path} {q.get('reportId')} {q.get('filter')}"
        n = seen[key] = seen.get(key, 0) + 1
        if u.path.endswith("/Login/Login"):
            return answer(200, {"IsAuthSuccessful": True, "userId": 7, "Token": "t1", "UserToken": "", "ErrorMessage": None})
        if u.path.endswith("/Login/RefreshToken"):
            return answer(200, {"Token": "t2"})
        if u.path.endswith("/GetSingleReportPreviewBE"):
            sql = {"58": GRN_SQL, "62": DISPATCH_SQL}.get(q["reportId"], 'SELECT "A" AS column_1')
            return answer(200, {"objBE": {"sqlQueryData": sql}})
        if u.path.endswith("/GetReportPreviewDataSource"):
            if q["reportId"] == "58":
                row = {f"column_51_{i}": f"v{i}" for i in range(1, 14)}
                row["column_51_2"] = "2026-12-01T00:00:00.000"
                row["column_51_7"] = 3
                rows = [row, dict(row, column_51_1="V2")]
                return answer(200, {"data": rows[:1] if n == 1 else rows, "totalCount": 2})
            row = {f"column_62_{i}": f"d{i}" for i in range(1, 9)}
            row["column_62_5"] = "2026-12-02T10:11:12"
            if q.get("filter"):
                return answer(200, {"data": [row], "totalCount": 1})
            return answer(503 if n > 1 else 200, {"data": [row, row], "totalCount": 2})
        return answer(599, f"no made-up answer for {r.method} {r.url}")

    return route


def erp() -> None:
    os.environ.update(ERP_SETTINGS)
    from ultron.workings.portals import erp as e
    e.time.sleep = lambda s: None                # type: ignore[attr-defined]
    results: list = []
    with Recorder(erp_route()) as rec:
        c = e.Erp("erp-user", "made-up pw", "UT-1")
        step(results, "web_encrypt", lambda: e.web_encrypt("made-up pw 12345"))
        step(results, "login", c.login)
        step(results, "grn", c.grn)
        step(results, "dispatch", c.dispatch)
        step(results, "packed", lambda: c.packed("myntra", date(2026, 12, 1)))
        step(results, "missing_fields", lambda: c.report(99, e.GRN_HEADERS))
    save("erp", rec.calls, results, ERP_SETTINGS)


# ------------------------------------------------------------------------------------------------------ SRM

SRM_LOGIN = """<html><form name="login" method="post" action="Dashboard.htm?x=1">
<input type="hidden" name="sap-login-XSRF" value="ab&#x3d;cd&amp;e"><input type="hidden" name="sap-client" value="421">
<input type="text" name="sap-user" value=""></form></html>"""
SRM_DASH = """<html>Welcome Made Up Vendor<form id="myform" method="post">
<input type="hidden" name="OnInputProcessing" value=""><input type="hidden" name="sap-ticket" value="t&#x3d;1">
</form></html>"""


def srm_route() -> Route:
    def route(r: httpx.Request):
        u = urlsplit(str(r.url))
        if u.netloc == "retsrm.ril.com" and r.method == "GET":
            return answer(200, SRM_LOGIN, [("set-cookie", "sap-usercontext=c1; path=/")])
        if u.netloc == "retsrm.ril.com" and "OnInputProcessing=SoaOpenSrcClick" in r.read().decode():
            return answer(302, "", [("location", "https://srm-rrscm.ril.com/login?sap-params=QUJD%3D%3D&x=1")])
        if u.netloc == "retsrm.ril.com":
            return answer(200, SRM_DASH, [("set-cookie", "MYSAPSSO2=s2; path=/; secure")])
        if u.path == "/login":
            return answer(200, "<html>app</html>", [("set-cookie", "waf=w1; Path=/")])
        if u.path.endswith("/authenticate"):
            return answer(200, {"token": "tk9", "vendorId": "V77"})
        if u.path.endswith("/fetch"):
            item = {"DOC_TYPE": "G4", "REF_DOC_NO_LONG": "R1", "VENDOR": "V77", "DOC_DATE": "01.12.2026",
                    "DOC_NO": "D1", "EBELN": "PO1", "FISC_YEAR": "2026", "amount": "-120.50", "due_date": "x",
                    "CLR_DOC_NO": "C1", "CLEAR_DATE": None, "ITEM_TEXT": "made up", "type": "Payment", "INV_REF": "I1"}
            return answer(200, {"param": {"T_ITEMS": [item, dict(item, DOC_NO="D2", amount="99")]}})
        return answer(599, f"no made-up answer for {r.method} {r.url}")

    return route


def srm() -> None:
    from ultron.workings.portals import srm as m
    results: list = []
    with Recorder(srm_route()) as rec:
        c = m.Srm("vendor-user", "made up pw")
        step(results, "login", c.login)
        step(results, "statement", lambda: c.statement(date(2026, 11, 1), date(2026, 12, 14)))
        step(results, "payment_rows", lambda: m.payment_rows(c.statement(date(2026, 12, 1), date(2026, 12, 2))))
    save("srm", rec.calls, results, {})


# ------------------------------------------------------------------------------------------------------ Slikk

SLIKK_SETTINGS = {"DASHBOARD_URL": "https://worker.example.com/", "DASHBOARD_TOKEN": "dash-token",
                  "SLIKK_MOBILE": "9000000001", "SMS_SHEET_ID": "sheet-1", "SLIKK_OTP_WAIT_SECONDS": "180"}
SLIKK_NOW = "2026-12-15T08:00:00+05:30"


def jwt(exp: int) -> str:
    part = base64.urlsafe_b64encode(json.dumps({"exp": exp}).encode()).decode().rstrip("=")
    return f"eyJhbGciOiJIUzI1NiJ9.{part}.made-up-signature"


SLIKK_TOKENS = [jwt(1798000000), jwt(1798000000).replace("made-up", "other"), jwt(1765000000)]


def slikk_route() -> Route:
    seen: dict[str, int] = {}

    def route(r: httpx.Request):
        u = urlsplit(str(r.url))
        q = dict(parse_qsl(u.query))
        n = seen[u.path] = seen.get(u.path, 0) + 1
        auth = r.headers.get("authorization", "")
        if u.path == "/api/portal-token/read":
            return answer(200, {"accessToken": SLIKK_TOKENS[min(n, 3) - 1], "deviceId": "old"})
        if u.path == "/api/portal-token":
            return answer(200, {"ok": True})
        if u.path == "/dashboard/user/profile":
            if SLIKK_TOKENS[1] in auth:
                return answer(401, {"message": "expired"})
            return answer(200, {"data": {"company": [{"id": "321", "name": "Made Up"}]}})
        if u.path == "/v1/auth/dashboard/login":
            return answer(200, {"success": True, "message": "sent"})
        if u.path == "/v1/auth/verify-otp":
            return answer(200, {"data": {"accessToken": "new-access", "refreshToken": "new-refresh"}})
        if u.path == "/merchant/sales":
            if q["from"] == "2026-12-09" and n == 1:
                return answer(502, "<html>bad gateway</html>")
            lines = {"a": {"sku": "SKU-1", "order_date": "2026-12-10T00:00:00", "total_quantity": 2.5},
                     "b": {"sku": "SKU-2", "order_date": "2026-12-11", "total_quantity": "3"},
                     "c": {"sku": "SKU-3", "order_date": "2026-12-09", "total_quantity": 7},
                     "d": {"sku": "SKU-4", "order_date": "2026-12-10", "total_quantity": 0.5}}
            return answer(200, {"status": "success", "sku_wise_sales_data": lines})
        return answer(599, f"no made-up answer for {r.method} {r.url}")

    return route


SLIKK_SMS = [["12/15/2026 07:58:30", "VM-SLKCLB-T", "USE OTP: 111111 to log into your Slikk account"],
             ["12/15/2026 08:00:20", "VM-SLKCLB-T", "USE OTP: 246810 to log into your Slikk account"],
             ["15/12/2026 08:00:10", "AD-OTHER", "OTP: 999999 for your bank"],
             ["bad", "x"]]


def slikk() -> None:
    from datetime import datetime as real_dt

    os.environ.update(SLIKK_SETTINGS)
    os.environ.pop("SLIKK_COMPANY_ID", None)
    import importlib

    from ultron.workings.portals import slikk as m
    m = importlib.reload(m)                            # other goldens patch this module and leave it patched
    now = real_dt.fromisoformat(SLIKK_NOW)

    class Fixed(real_dt):
        @classmethod
        def now(cls, tz=None):  # type: ignore[override]
            return now.astimezone(tz) if tz else now.replace(tzinfo=None)

    m.datetime = Fixed                                 # type: ignore[misc]
    m.uuid.uuid4 = lambda: "device-1"                  # type: ignore[attr-defined]
    m.time.sleep = lambda s: None                      # type: ignore[attr-defined]
    polls = [0]

    def sms_rows(last: int = 60) -> list:
        polls[0] += 1
        return [] if polls[0] == 1 else SLIKK_SMS

    m.sms_rows = sms_rows                              # type: ignore[assignment]
    results: list = []
    with Recorder(slikk_route()) as rec:
        step(results, "expires", lambda: m.expires(SLIKK_TOKENS[0]))
        step(results, "otp_in", lambda: m.otp_in(SLIKK_SMS, real_dt.fromisoformat("2026-12-15T07:59:00+05:30")))
        step(results, "client_saved", lambda: m.client().company_id())
        step(results, "client_refused", lambda: m.client().headers["Authorization"])
        step(results, "client_expired", lambda: m.client().headers["Authorization"])
        s = m.Slikk("new-access")
        step(results, "units_by_day", lambda: m.units_by_day([date(2026, 12, 10), date(2026, 12, 11)], s))
    save("slikk", rec.calls, results, {**SLIKK_SETTINGS, "now": SLIKK_NOW, "first_token": SLIKK_TOKENS[0]})


# ------------------------------------------------------------------------------------- OMSGuru return lookups


def oms_page(details: str, history: str, items: str) -> str:
    return (f"<html><body><div id='tab-details'><dl>{details}</dl></div>"
            f"<table><tr><th>Item</th><th>Qty</th></tr><tr><td>x</td><td>1</td></tr></table>"
            f"<table><tr><th>Status</th><th>Timestamp</th></tr>{history}</table>"
            f"<div id='order-items'>{items}</div><script>var x = 'Qty: 9 SCRIPT-SKU - no';</script></body></html>")


OMS_PAGES = {
    "101": oms_page(
        "<dt>Shipment Tracker:</dt><dd> FWD123 ( Delhivery Surface ) </dd><dt>Shipping Company:</dt><dd>Bluedart</dd>"
        "<dt>Shipment Tracker:</dt><dd>SECOND</dd>",
        "<tr><td>Return Received</td><td>2026-10-05 11:00</td></tr><tr><td>Delivered</td><td>2026-09-20</td></tr>",
        "<div class='item'><b>Qty: 1</b> <span>COORD-1-M - Blue Coord Set</span><p>Delivered</p>"
        "<div class='ret'>Return Received <i>Return Reason</i> Size issue <br>Return Log  RT260459 ( 2026-10-05)</div></div>"
        "<div class='item'><b>Qty: 2</b>\n<span>TOP-2-L - Red Top</span> <p>Delivered</p></div>"),
    "202": oms_page(
        "<dt>Shipment Tracker</dt><dd>AWB202</dd><dt>Shipping Company</dt><dd>Xpressbees</dd>",
        "<tr><td>In Transit</td><td>2026-12-01</td></tr>",
        "<div>Qty: 1 DRESS-3-S - Long Dress Shipped Return Init Return Reason Damaged</div>"),
    "303": oms_page(
        "<dt>Order</dt><dd>ORD3</dd>",
        "",
        "<div>Qty: 1 KURTA-4-M - Kurta Cancel Init Return Comments customer asked</div>"
        "<div>Qty: 1 KURTA-5-M - Kurta Return Received - RTV</div>"),
    "404": oms_page(
        "<dt>Shipment Tracker:</dt><dd>AWB999 ()</dd><dt>Shipping Company:</dt><dd>Ekart</dd>",
        "<tr><th>Packed</th><td>2026-11-01</td></tr>",
        "<div>Qty: 3 OTHER-9-XL - Other Packed</div>"),
    "505": "<html><body><form id='ClientIndexForm'><input name='email'></form></body></html>",
    "606": "<html><body><div id='order-items'>Qty: 1 MURX-1-S - Item Partial Return Received Return Reason x "
           "Return Log RT1 (2026-11-30 )</div></body></html>",
}
OMS_SEARCH = {"RAWB1|AWB": ["101"], "FAWB2|AWB": ["202"], "ORD3|order": ["303"], "RAWB5|AWB": ["404", "202"],
              "LOGIN|AWB": ["505"], "MF1|AWB": ["606"], "MO2|order": ["303"], "MF3|AWB": ["404"]}
OMS_RETURNS = [
    {"return_awb": "RAWB1", "forward_awb": "F1", "order_id": "O1", "sku": "LEA-COORD-1-M", "invoice": "INV1"},
    {"return_awb": "", "forward_awb": "FAWB2", "order_id": "O2", "sku": "dress-3-s", "invoice": 123},
    {"return_awb": None, "forward_awb": None, "order_id": "ORD3", "sku": "FSH-KURTA-4-M", "invoice": None},
    {"return_awb": "RAWB5", "forward_awb": "", "order_id": "", "sku": "NOPE-1", "invoice": "INV5"},
    {"return_awb": "NOTHING", "forward_awb": "", "order_id": "", "sku": "X", "invoice": ""},
    {"return_awb": "BAD", "forward_awb": "", "order_id": "", "sku": "X", "invoice": ""},
    {"return_awb": "LOGIN", "forward_awb": "", "order_id": "", "sku": "X", "invoice": ""},
]
OMS_MYNTRA = {"k1": {"forward_awb": "MF1", "return_awb": "", "order_id": ""},
              "k2": {"forward_awb": "", "return_awb": "NONE", "order_id": "MO2"},
              "k3": {"forward_awb": "MF3", "return_awb": "", "order_id": ""},
              "k4": {"forward_awb": "BAD", "return_awb": "", "order_id": ""},
              "k5": {"forward_awb": "", "return_awb": "", "order_id": ""}}


class FakeOms:
    workers = 3

    def search(self, term: str, kind: str = "AWB") -> list[str]:
        if not term:
            return []
        if term == "BAD":
            raise RuntimeError("search failed")
        return list(OMS_SEARCH.get(f"{term}|{kind}", []))

    def get(self, url: str, **kw):
        class Page:
            text = OMS_PAGES[url.rsplit("/", 1)[-1]]
        return Page()


def omsguru_returns() -> None:
    from ultron.workings.core import clients
    from ultron.workings.myntra_spf import pipeline
    from ultron.workings.portals import omsguru_returns as m
    results: list = []
    for oid in sorted(OMS_PAGES):
        step(results, f"page {oid}", lambda oid=oid: m.parse_order_page(OMS_PAGES[oid]))
    look = m.ReturnLookup(FakeOms())  # type: ignore[arg-type]
    for i, ret in enumerate(OMS_RETURNS):
        step(results, f"lookup {i}", lambda ret=ret: look.lookup(ret))
    step(results, "lookup_many", lambda: m.ReturnLookup(FakeOms()).lookup_many(OMS_RETURNS))  # type: ignore[arg-type]
    old = clients.omsguru
    clients.omsguru = FakeOms  # type: ignore[assignment]
    try:
        unread: set = set()
        notes: list = []
        step(results, "myntra", lambda: pipeline.oms_statuses(OMS_MYNTRA, notes, unread))
        step(results, "myntra_unread", lambda: sorted(unread))
        step(results, "myntra_notes", lambda: notes)
    finally:
        clients.omsguru = old  # type: ignore[assignment]
    save("omsguru_returns", [], results, {"pages": OMS_PAGES, "search": OMS_SEARCH, "returns": OMS_RETURNS,
                                          "myntra": OMS_MYNTRA})


# ----------------------------------------------------------------------------------------- Myntra Seller API

MAPI_DETAIL = {
    "S1": {"data": {"orderLineEntries": [
        {"orderLineId": 11, "status_code": "PK", "createdOn": "01-12-2026 10:15:00", "packedOn": "02-12-2026 09:00:01",
         "packByTime": "", "shipByTime": "03-12-2026 23:59:59", "invoiceDate": None, "cancelledOn": "bad",
         "sku": "SKU-A", "mrp": 1999, "lineFinalAmount": 899.5, "lineSellerFinalAmount": 700, "quantity": 1,
         "warehouse": "W1", "customerName": "never kept", "address": "never kept"},
        {"orderLineId": 12, "status_code": "PK", "sku": "SKU-B", "quantity": 2}]}},
    "S2": {"orderLineEntries": [{"orderLineId": 21, "status_code": "SH", "sku": "SKU-C", "createdOn": "05-12-2026 08:00:00"}]},
    "S3": {"data": {"orderLineEntries": [{"orderLineId": 31, "status_code": "WP", "sku": "SKU-D"}]}},
    "S4": {"data": {"orderLineEntries": [{"orderLineId": 41, "status_code": "SH", "sku": "SKU-E"}]}},
    "S 5/x": {"data": {"orderLineEntries": []}},
}


def mapi_route(failing: set) -> Route:
    """S4 fails once `failing` holds anything: open_lines reads every order (a failure there would cancel the
    orders not yet asked, a race), lines_of then meets the failure."""
    seen: dict[str, int] = {}

    def route(r: httpx.Request):
        u = urlsplit(str(r.url))
        q = dict(parse_qsl(u.query))
        n = seen[str(r.url)] = seen.get(str(r.url), 0) + 1
        if u.path == "/partner/v4/order/getOrderList":
            if q["startDate"] == "2026-11-01":
                return answer(400, {"statusType": "ERROR", "statusMessage": "EndDate cannot be greater than 7 days from startDate"})
            key = (q["statusCode"], q["startDate"], q["page"])
            pages = {("PK", "2026-12-01", "0"): ([{"orderId": 1, "orderLines": [{"sellerOrderId": "S1"}, {"sellerOrderId": "S2"}]}], 2),
                     ("PK", "2026-12-01", "1"): ([{"orderId": 2, "orderLines": [{"sellerOrderId": "S2"}, {"sellerOrderId": "S3"}]}], 2),
                     ("SH", "2026-12-01", "0"): ([{"orderId": 3, "orderLines": [{"sellerOrderId": "S1"}, {"sellerOrderId": ""},
                                                                                 {"sellerOrderId": "S4"}]}], 1),
                     ("SH", "2026-12-08", "0"): ([{"orderId": 5, "orderLines": [{"sellerOrderId": "S 5/x"}]}], None)}
            rows, total = pages.get(key, ([], 0))
            return answer(200, {"statusType": "SUCCESS", "data": rows, "pages": total})
        if u.path.startswith("/partner/v4/order/"):
            so = unquote(u.path.removeprefix("/partner/v4/order/"))
            if so == "S3" and n == 1:
                return answer(500, "<html>gateway</html>")
            if so == "S4" and failing:
                return answer(500, {"message": "internal error"})
            return answer(200, MAPI_DETAIL[so])
        if u.path.endswith("/getInvoiceDetails/"):
            return answer(200, {"statusType": "SUCCESS", "data": {"invoiceNumber": "INV-9"}})
        if u.path.startswith("/partner/v4/packet/"):
            return answer(200, {"statusType": "ERROR", "statusMessage": "bad packet"})
        if u.path == "/partner/v4/returns/returnRecon":
            return answer(403, {"message": "This request is not valid"})
        return answer(599, f"no made-up answer for {r.method} {r.url}")

    return route


def jwt_exp(exp: int) -> str:
    part = base64.urlsafe_b64encode(json.dumps({"exp": exp}).encode()).decode().rstrip("=")
    return f"eyJhbGciOiJIUzI1NiJ9.{part}.sig"


MAPI_CHANNEL_PAGES = {
    "45111": f"<form><input name='data[ChannelCompany][api_token]' value='{json.dumps({'access_token': jwt_exp(4102444800), 'refresh_token': 'r'})}'></form>",
    "47460": f"<form><textarea name='data[ChannelCompany][api_token]'> {jwt_exp(1577880000)} </textarea></form>",
    "49234": "<form><input name='data[ChannelCompany][api_token]' value=''></form>",
    "64106": "<form><input name='data[ChannelCompany][api_token]' value='not-a-jwt'></form>",
}


def myntra_api() -> None:
    from ultron.core import retry
    import importlib

    from ultron.workings.portals import myntra_api as m
    m = importlib.reload(m)                            # other goldens patch this module and leave it patched
    os.environ.pop("MYNTRA_OMSGURU_CHANNELS", None)
    real_sleep = retry.time.sleep
    retry.time.sleep = lambda s: None  # type: ignore[attr-defined]
    try:
        myntra_api_steps(m)
    finally:
        retry.time.sleep = real_sleep  # type: ignore[attr-defined]


def myntra_api_steps(m) -> None:
    results: list = []
    failing: set = set()
    with Recorder(mapi_route(failing)) as rec:
        api = m.MyntraApi("made-up-token", "C45111W17453", "https://api.example.com/")
        step(results, "too_wide", lambda: api.order_list_page("PK", date(2026, 11, 1), date(2026, 11, 20)))
        open_at = len(rec.calls)
        step(results, "open_lines", lambda: api.open_lines(date(2026, 12, 1), date(2026, 12, 10), ("PK", "SH"), 3))
        failing.add("S4")
        first = len(rec.calls)
        step(results, "lines_of", lambda: api.lines_of(["S1", "S2", "S3", "S4", "S 5/x"], 3, skip_failed=True))
        # the workers' calls come in any order: kept by URL (a stable sort keeps each order's own tries in order)
        rec.calls[first:] = sorted(rec.calls[first:], key=lambda c: c["url"])
        rec.calls[open_at:first] = sorted(rec.calls[open_at:first], key=lambda c: c["url"])
        step(results, "packet", lambda: api.packet("P/1 2"))
        step(results, "invoice", lambda: api.invoice_details("P9"))
        step(results, "recon", lambda: api.return_recon(date(2026, 12, 1), date(2026, 12, 5)))

    class Oms:
        def get(self, url):
            class Page:
                text = MAPI_CHANNEL_PAGES[url.split("/")[-3]]
            return Page()
    for account in ("main", "DBCC", "FMCC", "EXIM", "NOPE"):
        step(results, f"token {account}", lambda a=account: m.borrowed_token(a, Oms()))
    save("myntra_api", rec.calls, results, {"channel_pages": MAPI_CHANNEL_PAGES})


# ------------------------------------------------------------------------------------------------ Myntra Ads

ADS_PASTED = json.dumps({"cookie": "erp.at=A1; other=x; session=S1; erp.at=A2; erp.rt=R1; =bad; noval"})


def ads_route() -> Route:
    seen: dict[str, int] = {}

    def route(r: httpx.Request):
        u = urlsplit(str(r.url))
        n = seen[u.path] = seen.get(u.path, 0) + 1
        if u.path == "/api/portal-token/read":
            return answer(200, ADS_PASTED.encode(), [("content-type", "text/plain")])
        if u.path == "/api/portal-token":
            return answer(200, {"ok": True})
        if u.path == "/api/boot/mintadvantage":
            if "session=GONE" in r.headers.get("cookie", ""):
                return answer(403, {"message": "Forbidden:Unauthorized"})
            teams = [{"values": [{"value": "AA123"}, {"value": "BA9"}]}, {"values": [{"value": "AA123"}, {"value": "BA9"}]},
                     {"values": [{"value": "AA77"}]}, {"values": [{"value": "BA5"}, {"value": "AA5"}, "x", {"value": None}]}]
            return 200, [("content-type", "application/json"), ("set-cookie", "erp.at=A3; Path=/; HttpOnly"),
                         ("set-cookie", "_xsrf=X1; Path=/")], json.dumps({"user": {"name": "u", "teams": teams}}).encode()
        if u.path == "/api/mint/accounts/ad-account/details":
            return answer(200, {"data": {"accountName": " Bindal Ads ", "brandCodes": ["B1", "B2"]}})
        if u.path == "/api/mint/reporting/getSummary":
            return answer(200, {"status": {"statusType": "SUCCESS"}, "data": {"overall_summary": {"spend": "91027"}}})
        if u.path == "/api/mint/reporting/getReport":
            body = json.loads(r.content)
            if body["report_view"] == "REPORT_VIEW_STYLE_VIEW" and n == 3:
                return answer(502, "<html>bad gateway</html>")
            page = body["pagination_context"]["page_number"]
            rows = [{"id": f"{body['report_view'][-4:]}-{page}-{i}", "spend": i} for i in range(50 if page == 1 else 2)]
            return answer(200, {"data": {"report_data": "level", "total_records": 52,
                                         "level": {"empty": [], "rows": rows, "n": 3}}})
        if u.path == "/api/mint/getWalletSummary":
            return answer(404, "not here")
        if u.path == "/api/mint/khabri/getActionCards":
            return answer(200, {"status": {"statusType": "ERROR", "statusMessage": ""}})
        return answer(599, f"no made-up answer for {r.method} {r.url}")

    return route


def myntra_ads() -> None:
    import importlib
    from datetime import datetime as real_dt

    from ultron.workings.portals import myntra_ads as m
    m = importlib.reload(m)                            # other goldens patch this module and leave it patched
    settings = {"DASHBOARD_URL": "https://worker.example.com", "DASHBOARD_TOKEN": "dash-token"}
    os.environ.update(settings)
    now = real_dt.fromisoformat("2026-12-15T08:30:00+05:30")

    class Fixed(real_dt):
        @classmethod
        def now(cls, tz=None):  # type: ignore[override]
            return now.astimezone(tz) if tz else now.replace(tzinfo=None)

    m.datetime = Fixed                                 # type: ignore[misc]
    results: list = []
    with Recorder(ads_route()) as rec:
        step(results, "parse_curl", lambda: m.parse_cookies("curl 'x' -b 'erp.rt=R; session=S; x=1' -H 'a: b'"))
        step(results, "parse_lines", lambda: m.parse_cookies("accept\n*/*\ncookie\n  erp.at=T; _xsrf=Q\nreferer\nx"))
        step(results, "parse_header", lambda: m.parse_cookies("Cookie: session=Z; erp.at=Y"))
        step(results, "ms", lambda: [m.ms(date(2026, 12, 1)), m.ms(date(2026, 12, 1), True)])
        step(results, "day_of", lambda: [m.day_of(1764527400000).isoformat(), m.day_of("1764613799999").isoformat()])
        step(results, "num", lambda: [m.num("91027"), m.num(3), m.num({"total": "2.5", "direct": 1}), m.num(""), m.num(None),
                                      m.num({"direct": 1})])
        step(results, "expired", lambda: m.MyntraAds({"session": "GONE"}).boot())
        step(results, "no_login", lambda: m.MyntraAds({"erp.rt": "R"}))
        ads = m.connect()
        step(results, "accounts", lambda: [[a.ad_account, a.business, a.name, list(a.brands)] for a in ads.accounts])
        step(results, "cookies", lambda: ads.cookies())
        acc = ads.accounts[0]
        step(results, "details", lambda: (lambda d: [d.ad_account, d.business, d.name, list(d.brands)])(ads.details(acc)))
        step(results, "summary", lambda: ads.summary(acc, date(2026, 12, 1), date(2026, 12, 7)))
        step(results, "campaigns", lambda: ads.report(acc, m.VIEW_CAMPAIGN, date(2026, 12, 1), date(2026, 12, 7)))
        step(results, "styles", lambda: ads.report(acc, m.VIEW_STYLE, date(2026, 12, 1), date(2026, 12, 7),
                                                   campaign_id=42, ad_group_id="g7"))
        step(results, "wallet", lambda: ads.wallet(acc))
        step(results, "cards", lambda: ads.action_cards(acc))
    save("myntra_ads", rec.calls, results, {**settings, "now": now.isoformat()})


# ------------------------------------------------------------------------------------------------ Flipkart

FK_NOW = "2026-12-15T09:30:00"


def fk_request(rid: str, name: str, start: str, end: str, status: str, created: int) -> dict:
    return {"request_id": rid, "report_name": name, "created_at": created, "status": status,
            "filters": [{"name": "other", "value": ["x"]}, {"name": "date", "value": [start, end]}]}


DEC1 = 1764550000000          # 1 Dec 2026, made-up request times (far from any day's edge in any time zone)
NOV20 = 1763600000000


def fk_report_rows(name: str, n: int) -> tuple[list, list]:
    """(page 1, page 2) of the Fulfilment group's list for a report name, on the n-th read of that list."""
    if name == "Sales Report":
        status = "FILE_STORED" if n >= 3 else "IN_PROGRESS"
        return [fk_request("R1", name, "2026-12-01", "2026-12-07", status, DEC1),
                fk_request("R0", name, "2026-11-01", "2026-11-07", "FILE_STORED", NOV20)], []
        # R0: other dates, never picked
    if name == "Returns":
        old = fk_request("RT1", name, "2026-12-01", "2026-12-07", "FILE_STORED", NOV20)     # before made_from
        rows2 = [fk_request("R9", name, "2026-12-01", "2026-12-07", "FAILED", DEC1 + 5)] if n >= 2 else []
        rows1 = [old] + ([fk_request("R10", name, "2026-12-01", "2026-12-07", "FILE_STORED", DEC1 + 9)]
                         if n >= 4 else [])
        return rows1, rows2
    if name == "Stock":
        rows = [fk_request("ST1", name, "2026-12-01", "2026-12-07", "RUNNING", DEC1)]
        if n >= 3:
            rows.append(fk_request("ST2", name, "2026-12-01", "2026-12-07", "RUNNING", DEC1 + 1))
        return rows, []
    if name == "Bad":
        return [{"request_id": "BAD1", "report_name": "Bad", "created_at": "abc", "status": "DONE"}], []
    return [], []


FK_LISTINGS = {
    (("internal_state", "ACTIVE"),): (5, ["L1", "L2"]),
    (("internal_state", "ACTIVE"), ("vertical", "kurta")): (2, ["L1", "L3"]),
    (("internal_state", "ACTIVE"), ("vertical", "7")): (0, []),
    (("internal_state", "ACTIVE"), ("vertical", "saree")): (4, ["L4"]),
    (("internal_state", "ACTIVE"), ("vertical", "saree"), ("brand", "B1")): (1, ["L4"]),
    (("internal_state", "ACTIVE"), ("vertical", "saree"), ("brand", "B2")): (1, []),
    (("internal_state", "ACTIVE"), ("brand", "B1")): (1, ["L4"]),
    (("internal_state", "ACTIVE"), ("brand", "B2")): (2, ["L5", "L2"]),
    (("internal_state", "INACTIVATED_BY_FLIPKART"),): (9, ["X1"]),
    (("internal_state", "INACTIVATED_BY_FLIPKART"), ("vertical", "v1")): (9, ["X2"]),
    (("internal_state", "INACTIVATED_BY_FLIPKART"), ("vertical", "v1"), ("brand", "b1")): (9, ["X3"]),
}


def fk_route() -> Route:
    lists: dict[str, int] = {}
    seen: dict[str, int] = {}

    def route(r: httpx.Request):
        u = urlsplit(str(r.url))
        body = json.loads(r.read() or b"null")
        key = f"{r.method} {r.url} {json.dumps(body, sort_keys=True)}"
        n = seen[key] = seen.get(key, 0) + 1
        if u.path == "/" and r.method == "GET":
            return answer(200, "<html>Seller Hub</html>", [("set-cookie", "T=made-up-visitor; Path=/")])
        if u.path == "/login":
            if body["username"] == "bad@example.com":
                return answer(401, {"code": 1001, "message": "Invalid credentials", "data": None, "ok": False})
            return answer(200, {"code": 1000}, [("set-cookie", "SN=made-up-session; Path=/")])
        if u.path == "/getFeaturesForSeller":
            return answer(200, {"csrfToken": "csrf-1", "sellerId": "seller9",
                                "sellerDetails": {"displayName": "Made Up Seller"}})
        if u.path == "/napi/metrics/search":
            if body["interval"] == "MONTHLY":
                if body["page_number"] == 0:
                    return answer(200, {"total_pages": 2, "data": [
                        {"gross_units": 10, "gross_amount": 5000.5, "cancellation_units": 2, "return_units": None},
                        {"gross_units": "3", "return_amount": 120.25}]})
                return answer(200, {"total_pages": 2, "data": [{"gross_units": 1, "cancellation_amount": 99}]})
            day = body["filters"][0]["range_from"]
            if day == "2026-12-01":
                return answer(200, {"total_pages": None, "data": [{"gross_units": 4, "cancellation_units": 1},
                                                                  {"gross_units": 2.0}]})
            return answer(200, {"data": []})
        if u.path == "/napi/metrics/bizReport/report/getReportsV2":
            group, page, name = body["reportGroup"], body["starting_page"], body["reportName"]
            if group == "Tax Reports":
                return answer(500, "<html>server busy</html>")
            if group == "Analytics Report" and name == "Sales Report":
                return answer(200, {"report_requests": [fk_request("R0", name, "2026-11-01", "2026-11-07",
                                                                   "EXPIRED", NOV20)], "has_more": False})
            if group != "Fulfilment Reports":
                return answer(200, {"report_requests": [], "has_more": False})
            if page == 1:
                lists[name] = lists.get(name, 0) + 1
            rows1, rows2 = fk_report_rows(name, lists[name])
            return answer(200, {"report_requests": rows1 if page == 1 else rows2,
                                "has_more": page == 1 and bool(rows2)})
        if u.path == "/napi/metrics/bizReport/submitReport":
            name = dict(parse_qsl(u.query))["reportName"]
            if name == "Tax Invoice":
                return answer(500, {"message": "429: daily quota exceeded"})
            rid = {"Returns": ["R9", "R10"], "Stock": ["ST2", "ST3"]}[name][n - 1]
            return answer(200, {"request_id": {"request_id": rid}})
        if u.path.startswith("/napi/metrics/bizReport/downloadReport/"):
            return answer(200, XLSX, SHEET)
        if u.path == "/napi/listing/listingsDataForStates":
            f = body["search_filters"]
            k = tuple((k, v if isinstance(v, str) else v[0]) for k, v in f.items())
            if f["internal_state"] == "INACTIVE":
                return answer(200, {"listing_data_response": []})
            count, ids = FK_LISTINGS[k]
            return answer(200, {"count": count, "listing_data_response": [
                {"listing_id": i, "sku_id": f"SKU-{i}", "seen": len(k)} for i in ids]})
        if u.path == "/napi/listing/listingsFilterValues":
            field = body["requested_filter"]
            if body["internal_state"] == "INACTIVATED_BY_FLIPKART":
                return answer(200, {"search_filter_value": {field: [f"{field[0]}1"]}})
            tree = {"vertical": {"z_first": [{"id": "kurta", "display_name": "Kurta"}], "a_then": {"children": {"id": 7}},
                                 "m": ["kurta", "saree"]},
                    "brand": ["B1", "B2", "B1"]}[field]
            return answer(200, {"search_filter_value": {field: tree}})
        if u.path == "/napi/listing/listingsStockCount":
            if any(x["listing_id"] == "L9" for x in body):
                return answer(503, "<html>unavailable</html>")
            return answer(200, {x["listing_id"]: {"FBF": [], "NON_FBF": [{"quantity": 3, "locationId": "W1"}],
                                                  "asked": x["service_profile"]} for x in body})
        if u.path == "/napi/darwin/finalTier":
            return answer(200, {"tier": "silver"})
        if u.path == "/napi/graphql":
            ls = body["variables"]["listings"]
            if ls[0]["listing_id"] == "L3":
                return answer(200, {"data": None})
            return answer(200, {"data": {"getAverageSettlementPrice": {
                x["listing_id"]: {"selling_price": x.get("selling_price"), "settlement_value": 500} for x in ls}}})
        if u.path == "/orchestrator/graphql":
            op = body["operationName"]
            if op == "GetClosingFeeOrchestrator" and n == 1:
                return answer(502, "<html>bad gateway</html>")
            if op == "GetCollectionFeeOrchestrator":
                return answer(200, {"data": {"settlement": None}})
            field = {"GetPlatformFeeOrchestrator": "platformFee", "GetClosingFeeOrchestrator": "closingFee",
                     "GetReverseShippingFeeOrchestrator": "reverseShippingFee"}[op]
            return answer(200, {"data": {"settlement": {field: {"displayName": op, "slabs": [{"asp": {"start": 0}}]}}}})
        if u.path == "/napi/listing/priceUpdateHistory":
            if dict(parse_qsl(u.query))["id"] == "L2":
                return answer(404, "<html>no</html>")
            return answer(200, [{"channel": "SELLER_HUB", "timestamp": 1765000000000, "old_value": 600, "new_value": 650}])
        if u.path == "/napi/listing/updateSellingPrice":
            sku = next(iter(body["listingUpdate"]))
            if sku == "SKU2":
                return answer(200, {})
            return answer(200, {sku: {"status": "SUCCESS"}})
        return answer(599, f"no made-up answer for {r.method} {r.url}")

    return route


def flipkart() -> None:
    import importlib
    from datetime import datetime

    from ultron.workings.portals import flipkart as m
    m = importlib.reload(m)

    class Fixed(datetime):
        @classmethod
        def now(cls, tz=None):
            return cls.fromisoformat(FK_NOW)

    real_sleep = m.time.sleep
    m.time.sleep = lambda s: None  # type: ignore[attr-defined]
    m.datetime = Fixed  # type: ignore[misc]
    results: list = []
    try:
        with Recorder(fk_route()) as rec:
            bad = m.FlipkartClient("bad@example.com", "made-up password")
            step(results, "login refused", lambda: bad.login())
            c = m.FlipkartClient("seller@example.com", "made-up password")
            step(results, "login", lambda: c.login())
            step(results, "earn_more", lambda: c.earn_more(date(2026, 11, 1), date(2026, 11, 30)))
            step(results, "fbf_units", lambda: c.fbf_units([date(2026, 12, 1), date(2026, 12, 2)]))
            step(results, "sales report", lambda: c.report("Sales Report", date(2026, 12, 1), date(2026, 12, 7)))
            step(results, "returns report", lambda: c.report("Returns", date(2026, 12, 1), date(2026, 12, 7),
                                                             made_from=date(2026, 12, 1)))
            step(results, "quota", lambda: c.report("Tax Invoice", date(2026, 12, 1), date(2026, 12, 7)))
            step(results, "not ready", lambda: c.report("Stock", date(2026, 12, 1), date(2026, 12, 7), wait_minutes=0))
            step(results, "changed", lambda: c.report_requests(1, name="Bad"))
            c.LIST_MAX = 3
            step(results, "listings", lambda: c.listings("ACTIVE", page_size=2))
            step(results, "last_count", lambda: c.last_count)
            step(results, "listings none", lambda: c.listings("INACTIVE", page_size=2))
            step(results, "listings partial", lambda: c.listings("INACTIVE", page_size=2, complete=False))
            step(results, "listings over", lambda: c.listings("INACTIVATED_BY_FLIPKART", page_size=2))
            items = [{"listing_id": "L1", "service_profile": "FBF"}, {"listing_id": "L2", "service_profile": None},
                     {"listing_id": "L3"}]
            step(results, "stock", lambda: c.stock(items, chunk=2))
            step(results, "stock refused", lambda: c.stock([{"listing_id": "L9"}]))
            step(results, "tier", lambda: c.tier())
            calc = [{"listing_id": "L1", "selling_price": 999}, {"listing_id": "L2", "type": "reverse",
                                                                  "settlement_value": 500},
                    {"listing_id": "L3", "selling_price": 1}]
            step(results, "calculator", lambda: c.calculator(calc, "silver", chunk=2))
            step(results, "rate_card", lambda: c.rate_card("FSN1", "silver"))
            step(results, "price_history", lambda: c.price_history("L1"))
            step(results, "price_history refused", lambda: c.price_history("L2", "ssp"))
            step(results, "update", lambda: c.update_settlement("SKU 1/A", "FSN1", 1299.0, 899, 650, "Made Up Seller"))
            step(results, "update no answer", lambda: c.update_settlement("SKU2", "FSN2", 999, 500, 400, "Made Up Seller"))
            step(results, "seller_name", lambda: c.seller_name())
    finally:
        m.time.sleep = real_sleep  # type: ignore[attr-defined]
        importlib.reload(m)
    save("flipkart", rec.calls, results, {"now": FK_NOW})


# ------------------------------------------------------------------------------------------- OMSGuru stock

OST_NOW = "2026-12-15T10:00:00"
OST = "https://client.omsguru.com"


def ost_rack(rows: list[list[str]], total: int | None, head: str = "RackSpace") -> str:
    body = "".join("<tr>" + "".join(f"<td>{c}</td>" for c in r) + "</tr>" for r in rows)
    shown = f"<p>Showing {len(rows)} records out of {total:,} total</p>" if total is not None else ""
    return (f"<html><body>{shown}<table><thead><tr><th>#</th><th>{head}</th><th>Sku Code</th><th>In Stock</th>"
            f"<th>Blocked</th><th>Actions</th></tr></thead><tbody>{body}</tbody></table></body></html>")


OST_RACK = [[["1", "A1", "sku-1", "1,200", "0", "Edit"], ["2", "a1", "SKU-2", "5", "1", "Edit"]],
            [["3", "B2", "SKU-1", "7", "0", "Edit"], ["4", "A1", "SKU-1", "3", "0", "Edit"]]]


def ost_note(text: str, link: str = "", seen: str = "Unseen") -> str:
    a = f" <a href='{link}'>Download</a>" if link else ""
    return f"<tr><td>{text}{a}</td><td>{seen}</td><td><a href='/notifications/dismiss/1'>Dismiss Notification</a></td></tr>"


def ost_route(state: dict) -> Route:
    def route(request: httpx.Request):
        url, method = str(request.url), request.method
        path = url[len(OST):]
        if path == "/login" and method == "GET":
            return answer(200, "<html><body><form id='ClientIndexForm'></form></body></html>")
        if path == "/login":
            if b"bad%40example.com" in request.read():
                return answer(200, "<html><body><div class='alert'> Invalid   email or password </div>"
                                   "<form id=\"ClientIndexForm\"></form></body></html>")
            return answer(302, b"", [("location", f"{OST}/dashboard"), ("set-cookie", "CAKEPHP=s1; path=/")])
        if path == "/dashboard":
            return answer(200, "<html><head><meta name='csrf-token' content='tok-1'></head><body>Hi</body></html>")
        if path.startswith("/rack_spaces/index/page:"):
            page = int(path.rsplit(":", 1)[1])
            mode = state["rack"]
            if mode == "logout":
                return answer(302, b"", [("location", f"{OST}/login")])
            if mode == "changed":
                return answer(200, ost_rack([], 0, head="Rack"))
            if page == 2 and mode == "ok" and not state.get("rack500"):
                state["rack500"] = True
                return answer(500, "busy")
            if mode == "short":
                return answer(200, ost_rack(OST_RACK[0] if page == 1 else [], 5))
            return answer(200, ost_rack(OST_RACK[page - 1] if page <= 2 else [], 4))
        if path == "/notifications":
            notes = state["notes"]
            if state.get("submitted"):
                state["polls"] = state.get("polls", 0) + 1
                if state["polls"] >= 2:
                    notes = [ost_note("Import File - Update InStock Qty finished: 2 rows imported, 1 failed "
                                      "December 15, 2026 10:01:00 AM", "/notifications/download/77")] + notes
            return answer(200, "<html><body><table><tbody>" + "".join(notes) + "</tbody></table></body></html>")
        if path == "/notifications/download/77":
            return answer(200, "﻿Item SkuCode,Qty,File Import Errors\r\nsku-1,5,\r\n\"sku,9\",1,\" Unknown SKU \"\r\n"
                               "\r\nSKU-3,2,Rack missing\r\n".encode(), [("content-type", "text/csv")])
        if path == "/import_data/upload" and method == "GET":
            return answer(200, state["held"])
        if path == "/import_data/upload":
            state["held"] = [{"name": "stock.csv", "size": 10}]
            return answer(200, {"files": [{"name": "stock.csv"}]})
        if path == "/file_upload/file_upload/index/import_data":
            return answer(200, "<html><body><form id='fileupload' action='/import_data/upload'>"
                               "<input type='hidden' name='data[_Token][key]' value='k1'>"
                               "<input type='hidden' name='type' value='first'><input type='text' name='visible' value='x'>"
                               "<input type='hidden' name='type' value='import_data'><input type='file' name='files[]'>"
                               "</form></body></html>")
        if path == "/import_data" and method == "GET":
            return answer(200, "<html><head><meta name=\"csrf-token\" content=\"csrf-9\"></head><body></body></html>")
        if path == "/import_data":
            if request.read() == b"id=2":
                return answer(200, "<form id='ImportDataIndexForm' action='/import_data'>"
                                   "<input type='hidden' name='_method' value='POST'>"
                                   "<input type='hidden' name='data[ImportData][id]' value='2'>"
                                   "<input type='hidden' name='data[_Token][fields]' value='f 1'></form>")
            state["submitted"] = True
            return answer(200, "<html><body>Your file is queued</body></html>")
        if path == "/putaways":
            done = "Completed" if state.get("completed") else "Pending"
            return answer(200, "<html><body><table><thead><tr><th>Id</th></tr></thead><tbody>"
                               f"<tr><td>P1</td><td>bulk_inventory_x</td><td></td><td></td><td>Pending</td></tr>"
                               f"<tr><td>12</td><td>bulk_inventory_20261215 by bot</td><td>a</td><td>b</td><td>{done}</td></tr>"
                               "<tr><td>13</td><td>purchase_order 9</td><td>a</td><td>b</td><td>Pending</td></tr>"
                               "<tr><td>14</td><td>bulk_inventory_2</td><td>a</td><td>b</td><td>Draft</td></tr>"
                               "<tr><td>15</td><td>bulk_inventory_3</td></tr></tbody></table></body></html>")
        if path.startswith("/putaways/view/"):
            pid = path.rsplit("/", 1)[1]
            if pid == "404":
                return answer(404, "missing")
            forms = ""
            if pid == "12" and not state.get("assigned"):
                forms += ("<form action='/putaways/assignToSelf/12' method='post'>"
                          "<input type='hidden' name='_method' value='POST'><input type='hidden' name='t' value='a1'></form>")
            if pid == "12":
                forms += (f"<form action='{OST}/putaways/complete/12' method='post'>"
                          "<input type='hidden' name='_method' value='POST'><input type='hidden' name='t' value='c1'></form>")
            return answer(200, f"<html><body>{forms}<table><tr><th>Other</th></tr><tbody><tr><td>x</td></tr></tbody></table>"
                               "<table><thead><tr><th>Sku Id</th><th>Title</th><th>Rack Space</th><th>Good</th><th>Bad</th>"
                               "</tr></thead><tbody><tr><td>sku-1</td><td>Shirt</td><td>a1</td><td>1,000</td><td>0</td></tr>"
                               "<tr><td>SKU-2</td><td>Top</td><td>A1</td><td>2</td><td>0</td></tr>"
                               "<tr><td>SKU-1</td><td>Shirt</td><td>A1</td><td>4</td><td>1</td></tr>"
                               "<tr><td></td><td>Total</td><td></td><td>1006</td><td></td></tr></tbody></table></body></html>")
        if path == "/putaways/assignToSelf/12":
            state["assigned"] = True
            return answer(200, "ok")
        if path == "/putaways/complete/12":
            state["completed"] = True
            return answer(200, "ok")
        return answer(404, "not made up: " + url)
    return route


def omsguru_stock() -> None:
    import importlib
    from datetime import datetime

    from ultron.portals.omsguru import OmsGuruClient
    from ultron.workings.stock_update import oms as m
    m = importlib.reload(m)

    class Fixed(datetime):
        @classmethod
        def now(cls, tz=None):
            return cls.fromisoformat(OST_NOW)

    import time
    real_sleep = time.sleep
    time.sleep = lambda s: None  # type: ignore[assignment]
    m.datetime = Fixed  # type: ignore[misc]
    processing = ost_note("We are processing your Import File - Update InStock Qty December 15, 2026 09:45:00 AM")
    old_done = ost_note("Import File - Update InStock Qty finished: 3 rows imported December 14, 2026 06:00:00 PM",
                        "/notifications/download/70", "Seen")
    state: dict = {"rack": "ok", "notes": [old_done], "held": []}
    results: list = []
    try:
        with Recorder(ost_route(state)) as rec:
            step(results, "login refused", lambda: OmsGuruClient("bad@example.com", "made-up password").login())
            c = OmsGuruClient("bot@example.com", "made-up password")
            step(results, "login", lambda: c.login())
            step(results, "rack_stock", lambda: m.rack_stock(c, "a1"))
            state["rack"] = "changed"
            step(results, "rack changed", lambda: m.rack_stock(c, "A1"))
            state["rack"] = "short"
            step(results, "rack short", lambda: m.rack_stock(c, "A1"))
            state["rack"] = "logout"
            step(results, "rack logged out", lambda: m.rack_stock(c, "A1"))
            step(results, "import_csv", lambda: m.import_csv("W1", "A1", "ADD", {"SKU-1": 5, "SKU,9": 1, "SKU \"3\"": 2}))
            step(results, "not running", lambda: m.import_running(c))
            state["notes"] = [processing, old_done]
            step(results, "running", lambda: m.import_running(c))
            step(results, "running import", lambda: m.run_import(c, "stock.csv", b"a,b\r\n"))
            state["notes"] = [ost_note("Import File - Update InStock Qty no time"), old_done]
            step(results, "no time", lambda: m.import_running(c))
            state["notes"] = [old_done]
            state["held"] = [{"name": "someone.csv"}]
            step(results, "held import", lambda: m.run_import(c, "stock.csv", b"a,b\r\n"))
            state["held"] = []
            data = m.import_csv("W1", "A1", "ADD", {"SKU-1": 5, "SKU,9": 1})
            step(results, "run_import", lambda: m.run_import(c, "stock A1.csv", data))
            step(results, "putaways", lambda: [vars(p) for p in m.putaways(c)])
            step(results, "putaway_lines", lambda: m.putaway_lines(c, "12"))
            step(results, "putaway_lines missing", lambda: m.putaway_lines(c, "404"))
            step(results, "complete_putaway", lambda: m.complete_putaway(c, "12"))
            step(results, "complete again", lambda: m.complete_putaway(c, "13"))
    finally:
        time.sleep = real_sleep  # type: ignore[assignment]
        importlib.reload(m)
    save("omsguru_stock", rec.calls, results, {"now": OST_NOW})


# ------------------------------------------------------------------------------- the small outward calls

SVC_NOW = "2026-12-15T09:30:00"
SVC_WORKER = "https://worker.example.com/"
SVC_REPO = "made-up/ultron"


def svc_route(state: dict) -> Route:
    def route(request: httpx.Request):
        url = str(request.url)
        path = urlsplit(url).path
        q = dict(parse_qsl(urlsplit(url).query))
        if path == "/api/push/morning":
            return answer(200, {"ok": True})
        if path == "/api/push/broken":
            return answer(500, "worker down")
        if path == "/api/phone/status":
            state["status"] = state.get("status", 0) + 1
            if state["phase"] == "offline":
                return answer(200, {"at": 1})
            if state["status"] == 1 and state["phase"] == "late":
                return answer(502, "gateway")
            if state["status"] == 2 and state["phase"] == "late":
                return answer(200, b"not json")
            return answer(200, {"at": 1_765_791_000_000, "device": "made-up phone"})
        if path == "/api/phone/job":
            return answer(200, {"queued": True})
        if path == "/api/phone/collect":
            state["collect"] = state.get("collect", 0) + 1
            job = q.get("job", "")
            if job.startswith("gone-"):
                return answer(200, {"missing": True})
            if job.startswith("slow-"):
                return answer(200, {"taken": state["collect"] > 1})
            if state["collect"] == 1:
                return answer(503, "busy")
            if state["collect"] == 2:
                return answer(200, {"taken": True})
            return answer(200, {"done": True, "taken": True, "results": {"S1": "ok", "S2": 4}})
        if path == "/whatsapp.php":
            return answer(200, "APIKey is invalid" if q.get("apikey") == "bad" else "Message queued")
        if path == "/api/myntra-session/read":
            if q.get("account") == "dbcc":
                return answer(404, "none")
            return answer(200, '{"cookies": [{"name": "at", "value": "made-up", "domain": ".myntrainfo.com"}]}')
        if path == "/api/myntra-session":
            return answer(200 if q.get("account") == "main" else 403, {"ok": True})
        gh = f"/repos/{SVC_REPO}"
        if path == f"{gh}/actions/workflows":
            return answer(200, {"workflows": [{"path": ".github/workflows/ajio-tat.yml", "name": "AJIO TAT"},
                                              {"path": ".github/workflows/morning.yml", "name": "Morning"}]})
        run = {"id": 77, "name": "AJIO TAT", "status": "completed", "conclusion": "failure", "event": "schedule",
               "run_started_at": "2026-12-15T12:30:05Z", "updated_at": "2026-12-15T12:47:20Z",
               "head_sha": "abcdef1234567", "html_url": "https://github.com/made-up/ultron/actions/runs/77",
               "run_attempt": 2, "path": ".github/workflows/ajio-tat.yml@refs/heads/main"}
        if path == f"{gh}/actions/workflows/ajio-tat.yml/runs":
            return answer(200, {"workflow_runs": [run, {"id": 78, "name": "AJIO TAT", "status": "queued",
                                                        "head_sha": None}]})
        if path == f"{gh}/actions/runs/77":
            return answer(200, run)
        if path == f"{gh}/actions/runs/404":
            return answer(404, {"message": "Not Found"})
        if path == f"{gh}/actions/runs/77/jobs":
            return answer(200, {"jobs": [{"id": 1, "name": "run", "conclusion": "failure"}]})
        if path == f"{gh}/actions/workflows/ajio-tat.yml/dispatches":
            return answer(204, b"")
        if path == f"{gh}/actions/workflows/missing.yml/dispatches":
            return answer(422, {"message": "Workflow does not have 'workflow_dispatch' trigger"})
        if path == f"{gh}/actions/runs/77/rerun-failed-jobs":
            return answer(201, b"")
        if path == f"{gh}/actions/runs/78/rerun-failed-jobs":
            return answer(403, {"message": "Resource not accessible by integration"})
        return answer(404, "not made up: " + url)
    return route


def services() -> None:
    import importlib
    import time as real_time
    import types
    from datetime import datetime

    from ultron.integrations import github, whatsapp
    from ultron.workings.core import dashboard, phone
    from ultron.workings.portals import myntra

    # other golden cases stub these modules' functions and never put them back: start from the real modules
    for mod in (dashboard, phone, myntra):
        importlib.reload(mod)

    class Fixed(datetime):
        @classmethod
        def now(cls, tz=None):
            return cls.fromisoformat(SVC_NOW)

    clock = {"t": 0.0}

    def sleep(s):
        clock["t"] += s

    fake_time = types.SimpleNamespace(monotonic=lambda: clock["t"], sleep=sleep,
                                      time=lambda: 1_765_791_600 + clock["t"])
    keep = {k: os.environ.get(k) for k in ("DASHBOARD_URL", "DASHBOARD_TOKEN", "CALLMEBOT_PHONE", "CALLMEBOT_APIKEY",
                                           "GITHUB_TOKEN", "GH_TOKEN", "TZ")}
    os.environ.update({"DASHBOARD_URL": SVC_WORKER, "DASHBOARD_TOKEN": "made-up-token", "CALLMEBOT_PHONE": "+910000000000",
                       "CALLMEBOT_APIKEY": "made-up-key", "GITHUB_TOKEN": "made-up-gh", "TZ": "Asia/Kolkata"})
    real_time.tzset()
    real_api, real_token = github.api, github._token
    dashboard.datetime = Fixed  # type: ignore[misc]
    myntra.datetime = Fixed  # type: ignore[misc]
    phone.time = fake_time  # type: ignore[assignment]
    suffixes = iter(["a1b2c3d4e5", "f6a7b8c9d0", "0123456789", "9876543210"])
    phone.uuid = types.SimpleNamespace(uuid4=lambda: types.SimpleNamespace(hex=next(suffixes) + "ffff"))  # type: ignore[assignment]
    github.api = lambda: f"https://api.github.com/repos/{SVC_REPO}"  # type: ignore[assignment]
    github._token = None
    state: dict = {"phase": "ok"}
    results: list = []
    try:
        with Recorder(svc_route(state)) as rec:
            step(results, "publish", lambda: dashboard.publish("morning", {"units": 12, "label": "Mon ✓",
                                                                           "published_at": "old"}))
            step(results, "publish refused", lambda: dashboard.publish("broken", {"units": 1}))
            step(results, "phone status", lambda: phone.status())
            step(results, "phone online", lambda: phone.online())
            clock["t"] = 0.0
            step(results, "run_job", lambda: phone.run_job("myntra_style", ["S1", "S2"], wait_minutes=5,
                                                           poll_seconds=20))
            state.update(phase="late", status=0, collect=0)
            clock["t"] = 0.0
            step(results, "run_job late", lambda: phone.run_job("myntra_style", ["S1", "S2"], wait_minutes=5,
                                                                poll_seconds=20))
            state.update(phase="ok", status=0, collect=0)
            clock["t"] = 0.0
            step(results, "run_job gone", lambda: phone.run_job("gone", [1], wait_minutes=1, poll_seconds=20))
            state.update(phase="ok", status=0, collect=0)
            clock["t"] = 0.0
            step(results, "run_job slow", lambda: phone.run_job("slow", [1], wait_minutes=1, poll_seconds=25))
            state.update(phase="offline", status=0, collect=0)
            clock["t"] = 0.0
            step(results, "run_job offline", lambda: phone.run_job("never", [1], wait_minutes=1, poll_seconds=25))
            step(results, "run_job bad wait", lambda: phone.run_job("never", [1], wait_minutes=0))
            step(results, "whatsapp", lambda: whatsapp.send("Morning report: 12 units & 3 returns"))
            step(results, "whatsapp long", lambda: whatsapp.send("line \n" * 300))
            os.environ["CALLMEBOT_APIKEY"] = "bad"
            step(results, "whatsapp refused", lambda: whatsapp.send("x"))
            step(results, "myntra read", lambda: myntra.from_worker(os.getenv, "MAIN"))
            step(results, "myntra read none", lambda: myntra.from_worker(os.getenv, "DBCC"))
            cookies = [{"name": "at", "value": "made-up 2", "domain": "partnersapi.myntrainfo.com", "expires": 1}]
            step(results, "myntra save", lambda: myntra.save_to_worker(os.getenv, cookies, "MAIN"))
            step(results, "myntra save refused", lambda: myntra.save_to_worker(os.getenv, cookies, "FMCC"))
            step(results, "myntra save nothing", lambda: myntra.save_to_worker(os.getenv, [], "MAIN"))
            step(results, "workflows", lambda: github.workflows())
            step(results, "runs", lambda: github.runs("ajio-tat.yml", 150))
            step(results, "run", lambda: github.run(77))
            step(results, "run missing", lambda: github.run(404))
            step(results, "jobs", lambda: github.jobs(77))
            step(results, "dispatch", lambda: github.dispatch("ajio-tat.yml", {"days": 3, "fresh": True, "note": None}))
            step(results, "dispatch refused", lambda: github.dispatch("missing.yml", {}, ref="dev"))
            step(results, "rerun", lambda: github.rerun_failed(77))
            step(results, "rerun refused", lambda: github.rerun_failed(78))
    finally:
        for k, v in keep.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        real_time.tzset()
        github.api, github._token = real_api, real_token  # type: ignore[assignment]
        for mod in (dashboard, phone, myntra):
            importlib.reload(mod)
    save("services", rec.calls, results, {"now": SVC_NOW, "worker": SVC_WORKER, "repo": SVC_REPO,
                                          "time": 1_765_791_600})


# ------------------------------------------------------------------------------------------- Myntra partner portal

MP_NOW = "2026-12-15T10:00:00"            # IST
MP_T0 = 1797309000                        # MP_NOW as epoch seconds
MP_API = "https://partnersapi.myntrainfo.com/api/partners"
MP_BASE = "https://partnersapi.myntrainfo.com/api"
MP_SPF = "https://partnersapi.myntrainfo.com/api/spf"
MP_BLOB = "https://blob.example.com"


def mp_ms(iso: str) -> int:
    from datetime import datetime, timedelta, timezone
    return int(datetime.fromisoformat(iso).replace(tzinfo=timezone(timedelta(hours=5, minutes=30))).timestamp() * 1000)


def mp_job(jid: int, rid: int, status: str, created: str, start: str | None, end: str | None,
           part: str = "PPMP", file: str | None = None, msg: str | None = None) -> dict:
    q = {"storeId": 2297, "partnerType": part}
    if start:
        q |= {"reportStartDate": start, "reportEndDate": end}
    job = {"id": jid, "reportId": rid, "status": status, "createdOn": mp_ms(created), "queryParams": q}
    if file:
        job["successFile"] = f"{MP_BLOB}/reports/{file}?sig={jid}"
    if msg:
        job["statusMessage"] = msg
    return job


MP_JOBS = [
    mp_job(501, 4, "COMPLETED", "2026-12-15T07:30:00", "2026-12-13", "2026-12-14", file="Seller_Orders_Report_501.csv"),
    mp_job(500, 4, "COMPLETED", "2026-12-10T08:00:00", "2026-12-01", "2026-12-09", file="Seller_Orders_Report_500.csv"),
    mp_job(499, 12, "COMPLETED", "2026-12-15T08:00:00", "2026-12-01", "2026-12-14", file="Seller_Returns_Report_499.csv"),
    mp_job(498, 4, "FAILED", "2026-12-06T08:00:00", "2026-12-01", "2026-12-05", msg="expired"),
    mp_job(497, 70, "RUNNING", "2026-12-15T09:00:00", "2026-12-13", "2026-12-14", part="SJIT"),
]
MP_CSV = {
    "501": "Order Id,Created On,Delivered On\nO1,2026-12-13 10:00:00,\nO2,2026-12-14 18:30:00.5,2026-12-15 03:20:00\n",
    "500": "order id,created on\nO0,2026-12-09 21:00:00\n",
    "603": "Order Id,Created On\nO3,2026-12-14 12:00:00\n",
    "604": "Order Id,Created On\nO4,2026-12-05 12:00:00\n",
}


def mp_route(state: dict) -> Route:
    import gzip

    def ok(data: object = None, **status) -> tuple:
        body: dict = {"status": {"statusType": "SUCCESS", **status}}
        if data is not None:
            body["data"] = data
        return answer(200, body)

    def route(request: httpx.Request):
        url = str(request.url)
        u = urlsplit(url)
        q = dict(parse_qsl(u.query))
        path = u.path
        mode = state.get("mode", "")
        if u.netloc == "blob.example.com":
            if request.method == "PUT":
                return answer(201)
            if path.endswith(".pdf"):
                return answer(200, b"%PDF-1.4 made up", [("content-type", "application/pdf")])
            return answer(404)
        if path == "/api/partners/report/jobs/getWaitingTime":
            if mode == "auth" and state.setdefault("n", 0) == 0:
                state["n"] = 1
                return answer(200, {"status": {"statusType": "ERROR",
                                               "statusMessage": "Authorization could not be completed"}})
            if mode == "out":
                return answer(401, "<html>login</html>")
            if mode == "page":
                return answer(200, "<html><form id='login'></form></html>")
            if mode == "down":
                return answer(503, "<html>Service Unavailable</html>")
            if mode == "error":
                return answer(200, {"status": {"statusType": "ERROR", "statusMessage": "Bad thing"}})
            return answer(200, {"data": 5, "status": {"statusType": "SUCCESS"}},
                          [("set-cookie", "rt=R2; Domain=.myntrainfo.com; Path=/"), ("set-cookie", "hc=H1; Path=/")])
        if path == "/api/boot/partners":
            return answer(200, '{"partner": {"sellerId": "19170", "name": "x"}}')
        if path == "/api/location/otc":
            return answer(200, {"otcDetails": [
                {"courierCode": "MYS", "otc": "4321", "status": {"statusMessage": "ok"}},
                {"courierCode": "MYE", "otc": None, "status": {"statusMessage": "no trip today"}}]})
        if path == "/api/partners/report/summary/payment-history":
            page = int(q["pageNo"])
            if mode == "badpay":
                return ok({"payments": [{"utrNumber": "U9", "paymentDate": "2026-12-01", "amount": "x",
                                         "yearMonth": 202612, "paymentMethod": "NEFT"}], "totalElements": 1})
            rows = [[{"utrNumber": "U1", "paymentDate": "2026-12-01", "amount": 1500.5, "yearMonth": 202612,
                      "paymentMethod": "NEFT", "utrDetailsLink": f"{MP_BLOB}/utr/U1.csv", "adviceId": 11},
                     {"utrNumber": "U2", "paymentDate": "2026-12-02", "amount": 20, "yearMonth": 202612,
                      "paymentMethod": "NEFT", "utrDetailsLink": None, "adviceId": "A-2"}],
                    [{"utrNumber": "U3", "paymentDate": "2026-12-03", "amount": "7.25", "yearMonth": "202612",
                      "paymentMethod": "RTGS"}]][page]
            return ok({"payments": rows, "totalElements": 3, "totalPages": 2})
        if path == "/api/partners/report/invoicing/getInvoice/":
            return answer(200, {"results": [
                {"invoiceNumber": "INV1", "documentType": "INVOICE", "totalAmount": 118.0, "invoiceDate": "2026-12-01",
                 "serviceType": "COMMISSION", "isInvoicePdfAvailable": True},
                {"invoiceNumber": "CN1", "documentType": "CREDIT_NOTE", "totalAmount": "-18", "invoiceDate": "2026-12-02",
                 "originalInvoiceNumber": "INV1"}], "totalCount": 2})
        if path == "/api/partners/report/invoicing/sellerInvoice/getDownloadableLinkForInvoice":
            if q["invoiceNumber"] == "INV1":
                return answer(200, {"statusType": "SUCCESS", "fileDownloadPath": f"{MP_BLOB}/inv/INV1.pdf?sig=2"})
            return answer(200, {"statusType": "FAILURE", "statusMessage": "not found"})
        if path == "/api/partners/report/summary/last-payment":
            return ok([{"prepaid": [{"adviceId": 11, "utrNumber": "U1"}],
                        "postpaid": [{"adviceId": 12, "utrNumber": "U1"}, {"adviceId": None, "utrNumber": "U2"},
                                     {"adviceId": 13, "utrNumber": "U3"}]}])
        if path == "/api/partners/report/summary/last-payment/breakup":
            page = int(q["page_number"])
            return ok({"content": [[{"orderId": 1}, {"orderId": 2}], [{"orderId": 3}]][page], "last": page == 1})
        if path == "/api/partners/report/jobs/search":
            jobs = list(MP_JOBS)
            phase = state.get("phase", "")
            if phase == "collect":
                state["polls"] = state.get("polls", 0) + 1
                done = state["polls"] >= 2
                jobs.insert(0, mp_job(603, 4, "COMPLETED" if done else "RUNNING", "2026-12-15T09:30:00",
                                      "2026-12-14", "2026-12-14", file="Seller_Orders_Report_603.csv" if done else None))
            if phase == "regen":
                jobs.insert(0, mp_job(604, 4, "COMPLETED", "2026-12-15T10:16:00", "2026-12-01", "2026-12-05",
                                      file="Seller_Orders_Report_604.csv"))
            if phase == "none":
                jobs = []
            start, size = int(q["start"]), int(q["fetchSize"])
            return ok(jobs[start:start + size])
        if path == "/api/partners/report/jobs/schedule":
            body = json.loads(request.read())
            if mode == "cooldown" and state.setdefault("n", 0) == 0:
                state["n"] = 1
                return answer(200, {"status": {"statusType": "ERROR", "statusMessage": "Report cool down period active"}})
            if body["reportId"] == 9:
                return ok([])
            jid = state["next"] = state.get("next", 600) + 1
            qp = body["queryParams"]
            return ok([{"id": jid, "reportId": body["reportId"], "status": "QUEUED", "createdOn": mp_ms(MP_NOW),
                        "queryParams": qp}])
        if path == "/api/file-manager/getDownloadUrl":
            name = q["url"].split("?")[0].rsplit("_", 1)[-1].split(".")[0]
            if name in MP_CSV:
                return answer(200, MP_CSV[name].encode(), [("content-type", "text/csv")])
            return answer(404, b"")
        if path == "/api/partners/seller-performance/style/ratings":
            body = json.loads(request.read())
            n = body["pageNo"]
            rows = [[{"styleId": 11, "styleLifetimeTotalRatings": 4, "styleLifetimeTotalReviews": 1,
                      "styleLifetimeAvgRating": 4.5},
                     {"styleId": "12", "styleLifetimeTotalRatings": 0, "styleLifetimeTotalReviews": 0,
                      "styleLifetimeAvgRating": None}],
                    [{"styleId": 13, "styleLifetimeTotalRatings": 9}]]
            return answer(200, {"data": rows[n] if n < 2 else [], "status": {"statusType": "SUCCESS", "totalCount": 3}})
        if path == "/api/pricing/jobtracker/job/filterjobs":
            return answer(200, {"data": [{"id": 77, "status": "COMPLETED", "successFileName": "old.csv",
                                          "createdOn": mp_ms("2026-12-14T11:00:00")}]})
        if path == "/api/pricing/triggerDownloadStyles/2297/BulkDownloadSeller":
            return answer(200, {"data": [{"id": 78, "status": "QUEUED"}]})
        if path == "/api/pricing/jobtracker/job/78":
            return answer(200, {"data": [{"id": 78, "status": "COMPLETED", "successFileName": "styles.csv"}]})
        if path == "/api/pricing/jobtracker/download":
            csv_text = b"brand,article type,ARTICLE NO,COLOR,STYLE ID,MRP\nB,Kurta,A1,Red,11,999\nB,Kurta,A2,Blue,12,899\n"
            # the gzip header's OS byte differs by Python version (3.12 writes 3, 3.13 writes 255): fixed at 255 so the
            # golden file is the same on every machine (CI compares it byte for byte)
            body = bytearray(gzip.compress(csv_text, mtime=0))
            body[9] = 255
            return answer(200, bytes(body), [("content-type", "application/octet-stream")])
        if path == "/api/spf/v2/getTickets":
            page = int(q["page"])
            rows = [[{"ticketId": 1, "orderLineId": 10, "orderId": 100, "issueCategory": "Wrong product",
                      "status": "OPEN", "createdOn": "2026-12-02T10:00:00Z", "lastModifiedOn": "2026-12-03T10:00:00Z",
                      "returnId": 7},
                     {"ticketId": 2, "orderLineId": "20", "orderId": 200, "issueCategory": "Damaged",
                      "status": "REJECT", "createdOn": "2026-12-04T10:00:00Z", "lastModifiedOn": "2026-12-05T10:00:00Z"}],
                    [{"ticketId": 3, "orderLineId": 30, "orderId": 300, "issueCategory": "Damaged",
                      "status": "ACCEPT", "createdOn": "2026-12-06T10:00:00Z", "lastModifiedOn": "2026-12-07T10:00:00Z",
                      "returnId": None}]]
            return ok(rows[page], totalCount=3)
        if path == "/api/spf/v2/fetchClaimByTicketId":
            return ok([MP_CLAIM])
        if path == "/api/spf/getComments":
            return ok([{"comment": "<p>Looked at it</p>", "user": "agent", "createdOn": "12-05-2026 10:00:00"}])
        if path == "/api/spf/updateClaim":
            return ok()
        if path == "/api/spf/createFwTicket":
            if mode == "gateway":
                return answer(504, "<html>Gateway Time-out</html>")
            return ok()
        if path == "/api/spf/fetchNewClaimSJIT":
            return ok([{"factCoreId": q["factCoreId"], "itemStatus": "SHIPPED", "ticketId": None}])
        if path == "/api/file-manager/getUploadToken/spfJob":
            name = q["fileNames"]
            return answer(200, {name: {"sasUrl": f"{MP_BLOB}/spf/{name}.xlsx?sv=1", "fileNameWithPath": f"jobs/{name}.xlsx"}})
        if path == "/api/spf/createRnrBulkTickets":
            return answer(200, {"jobId": "9", "status": {"statusType": "SUCCESS"}})
        if path == "/api/file-manager/getUploadToken/cms":
            name = q["fileNames"]
            return answer(200, {name: {"sasUrl": f"{MP_BLOB}/diy-assets/sel%2Fgrp%201.xlsx?sv=2"}})
        if path == "/api/diy-cataloguing/style-grouping/bulk-upload/submit":
            return answer(200, {"id": 31})
        if path == "/api/diy-cataloguing/style-grouping/find/entries":
            return answer(200, {"data": [{"id": 31, "status": "WAITING", "totalRecords": 2}]})
        if path == "/api/diy-cataloguing/style-grouping/export/report":
            return answer(200, {"fileDownloadPath": f"{MP_BLOB}/grouping/31.zip"})
        return answer(404, {"error": f"no route {path}"})

    return route


MP_CLAIM = {"ticketId": 9001, "status": "AWAITING_SELLER_RESPONSE", "orderId": 100, "returnId": 7, "trackingId": "T1",
            "skuId": 5, "styleId": 11, "issueCategory": "Wrong product", "description": "Wrong item came back",
            "eligibleForTagLoop": True, "returnTrackingId": "RT1", "finalAmount": 450.0, "ocrVerified": "true",
            "meta": "{\"a\": 1}", "videoProofUrls": "https://v.example/1.mp4, https://v.example/2.mp4",
            "shippingLabelProofUrl": "https://p.example/l.jpg", "productProofUrls": ["https://p.example/a.jpg", ""],
            "returnDeliveredDate": "2026-12-01", "styleInfo": {"x": 1}, "sellerId": 19170, "fwTicketId": None}


class MpCurl:
    """curl_cffi's Session for the recorder: the same calls, sent through httpx (so the transport above sees them)."""

    def __init__(self, impersonate=None):
        self.client = httpx.Client()
        self.cookies = self.client.cookies

    def request(self, method, url, *, headers=None, timeout=None, params=None, json=None, data=None,
                allow_redirects=True):
        return self.client.request(method, url, headers=headers, params=params, json=json, content=data,
                                   timeout=timeout, follow_redirects=allow_redirects)

    def get(self, url, **kw):
        return self.request("GET", url, **kw)

    def put(self, url, **kw):
        return self.request("PUT", url, **kw)


def myntra_portal() -> None:
    import importlib
    import time as real_time
    from datetime import date, datetime

    import curl_cffi.requests as cr
    import xlsxwriter.core as xcore

    from ultron.workings.portals import myntra as m

    class Fixed(datetime):
        @classmethod
        def now(cls, tz=None):
            return cls.fromisoformat(MP_NOW) if tz is None else cls.fromisoformat("2026-12-15T04:30:00+00:00")

    class Today(date):
        @classmethod
        def today(cls):
            return cls(2026, 12, 15)

    clock = {"t": 0.0}

    def sleep(s):
        clock["t"] += s

    saved = (real_time.sleep, real_time.time, real_time.monotonic, cr.Session, xcore.datetime)
    keep_tz = os.environ.get("TZ")
    os.environ["TZ"] = "Asia/Kolkata"
    real_time.tzset()
    real_time.sleep, real_time.time, real_time.monotonic = sleep, lambda: MP_T0 + clock["t"], lambda: clock["t"]
    cr.Session = MpCurl  # type: ignore[assignment,misc]
    xcore.datetime = Fixed  # type: ignore[misc]
    m.datetime, m.date = Fixed, Today  # type: ignore[misc]
    state: dict = {}
    results: list = []

    def jobs_view(jobs):
        return [[j["id"], j["status"]] for j in jobs]

    def mode(name: str, **more) -> None:
        state.clear()
        state.update(mode=name, **more)
        clock["t"] = 0.0

    try:
        saved_json = json.dumps({"savedAt": "2026-12-10T08:00:00Z", "cookies": [
            {"name": "at", "value": "A1", "domain": ".myntrainfo.com", "expires": 1797913800, "httpOnly": True},
            {"name": "rt", "value": "R1", "domain": ".myntrainfo.com", "path": "/", "expires": 1797654600,
             "httpOnly": True},
            {"name": "_abck", "value": "K", "domain": ".myntrainfo.com", "expires": 1797310000, "httpOnly": True},
            {"name": "ga", "value": "G", "domain": ".google.com"}]})
        with Recorder(mp_route(state)) as rec:
            def sess(s):
                return [s.cookies, s.saved_at.isoformat() if s.saved_at else None,
                        s.expires().isoformat() if s.expires() else None]
            step(results, "parse json", lambda: sess(m.parse_session(saved_json)))
            step(results, "parse header", lambda: sess(m.parse_session("Cookie: at=A; rt=B=C")))
            step(results, "parse curl", lambda: sess(m.parse_session("curl 'https://x' -b 'at=X; rt=Y' -H 'a: b'")))
            step(results, "parse cookie json", lambda: sess(m.parse_session('{"cookie": "at=Q"}')))
            step(results, "parse empty", lambda: sess(m.parse_session("  ")))
            step(results, "parse junk", lambda: sess(m.parse_session("nothing here")))
            s = m.parse_session(saved_json)
            step(results, "expiry warning", lambda: [
                m.expiry_warning(s, 3), m.expiry_warning(s, 10),
                m.expiry_warning(m.Session([{"name": "at", "value": "x"}], Fixed(2026, 12, 3, 9, 0)), 3),
                m.expiry_warning(m.Session([{"name": "at", "value": "x"}], Fixed(2026, 12, 1, 9, 0)), 3),
                m.expiry_warning(m.Session([{"name": "at", "value": "x"}]), 3)])
            step(results, "job_range", lambda: [list(r) if (r := m.job_range(j, j["reportId"])) else None for j in MP_JOBS])
            step(results, "plan", lambda: (lambda p: [jobs_view(p[0]), jobs_view(p[1]), p[2]])(
                m.plan(MP_JOBS, [date(2026, 12, d) for d in (8, 9, 10, 13, 14, 15)])))
            step(results, "exact covering", lambda: [
                (m.exact_job(MP_JOBS, 4, date(2026, 12, 13), date(2026, 12, 14)) or {}).get("id"),
                (m.exact_job(MP_JOBS, 4, date(2026, 12, 13), date(2026, 12, 13)) or {}).get("id"),
                (m.covering_job(MP_JOBS, 4, date(2026, 12, 2), date(2026, 12, 4)) or {}).get("id"),
                (m.covering_job(MP_JOBS, 12, date(2026, 12, 2), date(2026, 12, 14)) or {}).get("id"),
                (m.covering_job(MP_JOBS, 70, date(2026, 12, 13), date(2026, 12, 13)) or {}).get("id")])
            step(results, "data stamp", lambda: [str(m.data_stamp(MP_CSV["501"])), str(m.data_stamp(MP_CSV["500"])),
                                                  m.data_stamp("a,b\n1,2\n")])
            step(results, "data through", lambda: [
                m.data_through(datetime(2026, 12, 15, 3, 20)), m.data_through(datetime(2026, 12, 14, 21, 11)),
                m.data_through(datetime(2026, 12, 15, 9, 0)), m.data_through(datetime(2026, 12, 10, 5, 0)),
                m.data_through(None)])
            step(results, "last page", lambda: [m.last_page([], 0, 5, 2), m.last_page([1, 2], 2, 5, 2),
                                                 m.last_page([1, 2], 6, "5", 2), m.last_page([1], 1, None, 2),
                                                 m.last_page([1, 2], 2, None, 2)])
            step(results, "query_for", lambda: [m.query_for(4), m.query_for(70)])

            p = m.MyntraPortal(s)
            mode("")
            step(results, "check", lambda: p.check())
            mode("auth")
            step(results, "check auth retry", lambda: [p.check(), clock["t"]])
            mode("out")
            step(results, "check logged out", lambda: p.check())
            mode("page")
            step(results, "check page", lambda: p.check())
            mode("down")
            step(results, "check down", lambda: p.check())
            mode("error")
            step(results, "check error", lambda: p.check())
            mode("gateway")
            step(results, "dispute unsure", lambda: p.spf_dispute(MP_CLAIM, "Wrong rejection"))
            mode("")
            step(results, "partner_id", lambda: p.partner_id())
            step(results, "otc", lambda: p.otc(36, "PICKUP"))
            step(results, "payment_history", lambda: p.payment_history(date(2026, 12, 1), date(2026, 12, 14), size=2))
            mode("badpay")
            step(results, "payout shape", lambda: p.payment_history(date(2026, 12, 1), date(2026, 12, 14)))
            mode("")
            step(results, "invoices", lambda: p.invoices(date(2026, 12, 1), date(2026, 12, 14)))
            step(results, "invoice_pdf", lambda: p.invoice_pdf("INV1"))
            step(results, "invoice_pdf missing", lambda: p.invoice_pdf("INV2"))
            step(results, "advices", lambda: p.payment_advices())
            step(results, "breakup", lambda: p.payment_breakup(11, size=2))
            step(results, "jobs", lambda: jobs_view(p.jobs()))
            step(results, "all_jobs", lambda: jobs_view(p.all_jobs(page=3)))
            mode("cooldown")
            step(results, "schedule cooldown", lambda: [p.schedule(date(2026, 12, 13), date(2026, 12, 14), 12), clock["t"]])
            mode("")
            step(results, "schedule snapshot", lambda: p.schedule(None, None, 9, cooldown_wait=0))
            step(results, "ensure existing", lambda: p.ensure(4, date(2026, 12, 13), date(2026, 12, 14))["id"])
            step(results, "ensure fresh", lambda: p.ensure(4, date(2026, 12, 13), date(2026, 12, 14), fresh=True)["id"])
            mode("", phase="collect")
            queued = mp_job(603, 4, "QUEUED", "2026-12-15T09:30:00", "2026-12-14", "2026-12-14")
            step(results, "collect", lambda: [p.collect(queued), clock["t"]])
            mode("", phase="regen", next=603)
            step(results, "collect_or_regenerate", lambda: p.collect_or_regenerate(MP_JOBS[3]))
            mode("")
            step(results, "request", lambda: p.request([date(2026, 12, d) for d in (13, 14, 15)]))
            step(results, "request nothing", lambda: p.request([date(2026, 12, d) for d in (13, 14)]))
            step(results, "reports", lambda: (lambda r: [r[0], sorted(r[1])])(
                p.reports([date(2026, 12, 13), date(2026, 12, 14)], extra_from=date(2026, 12, 8))))
            mode("", phase="none")
            step(results, "reports none", lambda: (lambda r: [r[0], sorted(r[1]), clock["t"]])(
                p.reports([date(2026, 12, 16)], wait_minutes=1, ask=False)))
            mode("")
            step(results, "style_ratings", lambda: p.style_ratings(page_size=2))
            step(results, "style_list", lambda: [p.style_list(), clock["t"]])
            step(results, "spf_tickets", lambda: p.spf_tickets("PPMP", page_size=2, since=datetime(2026, 12, 1)))
            step(results, "spf_claim", lambda: p.spf_claim(9001))
            step(results, "spf_comments", lambda: p.spf_comments(55))
            step(results, "spf_reply", lambda: p.spf_reply(MP_CLAIM, "Please check the video " * 20))
            step(results, "spf_dispute", lambda: p.spf_dispute(MP_CLAIM, "Wrong rejection"))
            step(results, "spf_sjit_item", lambda: p.spf_sjit_item("FC1"))
            clock["t"] = 1.5
            step(results, "spf_bulk_claim", lambda: p.spf_bulk_claim([111, "A-2"], "Wrong product", "made up", seller=19170))
            step(results, "spf_bulk_claim empty", lambda: p.spf_bulk_claim([], "x", "y"))
            step(results, "grouping submit", lambda: p.style_grouping_submit("grp 1.xlsx", XLSX))
            step(results, "grouping jobs", lambda: p.style_grouping_jobs())
            step(results, "grouping report", lambda: p.style_grouping_report(31))
            step(results, "cookies", lambda: p.cookies())
    finally:
        real_time.sleep, real_time.time, real_time.monotonic, cr.Session, xcore.datetime = saved
        if keep_tz is None:
            os.environ.pop("TZ", None)
        else:
            os.environ["TZ"] = keep_tz
        real_time.tzset()
        importlib.reload(m)
    save("myntra_portal", rec.calls, results, {"now": MP_NOW, "time": MP_T0, "jobs": MP_JOBS, "csv": MP_CSV,
                                               "claim": MP_CLAIM, "saved": saved_json, "xlsx": b64(XLSX)})


# ------------------------------------------------------------------------------------------- GitHub run output

GHO_REPO = "made-up/ultron"
GHO_KEY = "made-up-artifact-key"
GHO_BLOB = "https://blob.example.com"


def gho_targz(files: dict[str, str]) -> bytes:
    """A tar.gz of `files` that is the same on every run (no times, no owners)."""
    import tarfile
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.PAX_FORMAT) as tar:
        for name, text in files.items():
            data = text.encode()
            info = tarfile.TarInfo(name)
            info.size, info.mtime, info.mode = len(data), 0, 0o644
            tar.addfile(info, io.BytesIO(data))
    # written by hand: gzip.compress's header (the OS byte) and zlib's deflate differ between Python and zlib builds
    import zlib
    data = raw.getvalue()
    packer = zlib.compressobj(0, zlib.DEFLATED, -15)
    body = packer.compress(data) + packer.flush()
    return (b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\xff" + body
            + zlib.crc32(data).to_bytes(4, "little") + (len(data) & 0xFFFFFFFF).to_bytes(4, "little"))


def gho_encrypt(data: bytes, salt: bytes) -> bytes:
    """openssl enc -aes-256-cbc -pbkdf2 -iter 200000 -salt, with a made-up fixed salt."""
    from cryptography.hazmat.primitives import hashes, padding
    from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
    from cryptography.hazmat.primitives.kdf.pbkdf2 import PBKDF2HMAC
    key_iv = PBKDF2HMAC(hashes.SHA256(), 48, salt, 200000).derive(GHO_KEY.encode())
    pad = padding.PKCS7(128).padder()
    enc = Cipher(algorithms.AES(key_iv[:32]), modes.CBC(key_iv[32:])).encryptor()
    return b"Salted__" + salt + enc.update(pad.update(data) + pad.finalize()) + enc.finalize()


def gho_zip(members: dict[str, bytes]) -> bytes:
    raw = io.BytesIO()
    with zipfile.ZipFile(raw, "w", zipfile.ZIP_STORED) as z:
        for name, data in members.items():
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.create_system, info.external_attr = 3, 0o644 << 16      # the same on Windows and Linux
            z.writestr(info, data)
    return raw.getvalue()


def gho_route() -> Route:
    gh = f"/repos/{GHO_REPO}"
    long_name = "output/files/" + "a-long-folder-name-for-the-pax-header/" * 3 + "sheet.csv"
    zips = {
        "1": gho_zip({"output.tar.gz.enc": gho_encrypt(gho_targz(
            {"output/run.log": "run 91 started\nall done\n", "output/files/a.csv": "sku,units\nS1,4\n",
             long_name: "x,y\n", "other/skipped.txt": "not under output\n"}), b"made-up1")}),
        "2": gho_zip({"x/output.tar.gz.enc": gho_encrypt(gho_targz({"run.log": "second artifact\n"}), b"made-up2")}),
        "3": gho_zip({"readme.txt": b"no encrypted output here"}),
        "4": gho_zip({"output.tar.gz.enc": gho_encrypt(gho_targz({"output/run.log": "run 92 so far\n"}),
                                                        b"made-up3")}),
        "5": gho_zip({"output.tar.gz.enc": b"Salted__made-up4" + b"\x00" * 32}),
    }
    arts = {
        "91": [{"name": "run-output", "archive_download_url": f"https://api.github.com{gh}/actions/artifacts/1/zip"},
               {"name": "bad name!", "archive_download_url": f"https://api.github.com{gh}/actions/artifacts/2/zip"},
               {"name": "notes", "archive_download_url": f"https://api.github.com{gh}/actions/artifacts/3/zip"}],
        "92": [{"name": "agent-watch", "archive_download_url": f"https://api.github.com{gh}/actions/artifacts/4/zip"}],
        "93": [],
        "94": [{"name": "run-output", "archive_download_url": f"https://api.github.com{gh}/actions/artifacts/1/zip"}],
        "95": [{"name": "broken", "archive_download_url": f"https://api.github.com{gh}/actions/artifacts/5/zip"}],
    }
    status = {"91": "completed", "92": "in_progress", "93": "completed", "94": "completed", "95": "completed"}

    def route(request: httpx.Request):
        u = urlsplit(str(request.url))
        if u.netloc == "blob.example.com":
            return answer(200, zips[u.path.rsplit("/", 1)[-1]], [("content-type", "application/zip")])
        m = re.fullmatch(rf"{gh}/actions/runs/(\d+)/artifacts", u.path)
        if m:
            return answer(200, {"total_count": len(arts[m[1]]), "artifacts": arts[m[1]]})
        m = re.fullmatch(rf"{gh}/actions/artifacts/(\d+)/zip", u.path)
        if m:
            return answer(302, b"", [("location", f"{GHO_BLOB}/artifacts/{m[1]}")])
        m = re.fullmatch(rf"{gh}/actions/runs/(\d+)", u.path)
        if m:
            return answer(200, {"id": int(m[1]), "name": "Agent", "status": status[m[1]], "conclusion": None,
                                "path": ".github/workflows/agent.yml", "run_started_at": "2026-12-15T04:00:00Z",
                                "updated_at": "2026-12-15T04:06:30Z", "head_sha": "abcdef1234567",
                                "html_url": f"https://github.com{gh}/actions/runs/{m[1]}", "run_attempt": 1})
        return answer(404, {"message": "Not Found"})
    return route


def gho_listing(base: Path, got: Path | None) -> object:
    if got is None:
        return None
    files = {str(p.relative_to(got)).replace("\\", "/"): p.read_text(encoding="utf-8")
             for p in sorted(got.rglob("*")) if p.is_file()}
    return {"at": str(got.relative_to(base)).replace("\\", "/"), "files": files}


def github_output() -> None:
    import tempfile
    import types

    from ultron.integrations import github

    real_api, real_token, real_config = github.api, github._token, github.config
    keep = os.environ.get("ARTIFACT_KEY")
    results: list = []
    with tempfile.TemporaryDirectory() as tmp:
        base = Path(tmp)
        github.api = lambda: f"https://api.github.com/repos/{GHO_REPO}"  # type: ignore[assignment]
        github._token = "made-up-gh"
        github.config = types.SimpleNamespace(get=lambda: types.SimpleNamespace(output=base, repo=GHO_REPO))
        os.environ["ARTIFACT_KEY"] = GHO_KEY
        runs = base / "agent" / "run-output"
        try:
            with Recorder(gho_route()) as rec:
                step(results, "output", lambda: gho_listing(runs, github.output(91)))
                step(results, "output cached", lambda: gho_listing(runs, github.output(91)))
                step(results, "output running", lambda: gho_listing(runs, github.output(92)))
                step(results, "output running again", lambda: gho_listing(runs, github.output(92)))
                step(results, "output none", lambda: gho_listing(runs, github.output(93)))
                step(results, "output broken", lambda: gho_listing(runs, github.output(95)))
                del os.environ["ARTIFACT_KEY"]
                step(results, "output no key", lambda: gho_listing(runs, github.output(94)))
                step(results, "done files", lambda: {p.name: p.read_text(encoding="utf-8")
                                                     for p in sorted(runs.glob("*.done"))})
        finally:
            github.api, github._token, github.config = real_api, real_token, real_config  # type: ignore[assignment]
            if keep is None:
                os.environ.pop("ARTIFACT_KEY", None)
            else:
                os.environ["ARTIFACT_KEY"] = keep
    save("github_output", rec.calls, results, {"repo": GHO_REPO, "key": GHO_KEY})


# ------------------------------------------------------------------------------------------- Myntra pricing

MPR_ROOT = "https://partnersapi.myntrainfo.com/api"


def mpr_route(state: dict) -> Route:
    def ok(data: object) -> tuple:
        return answer(200, data)

    def route(request: httpx.Request):
        u = urlsplit(str(request.url))
        path, mode = u.path, state.get("mode", "")
        body = json.loads(request.read() or b"null")
        if u.netloc == "blob.example.com":
            return answer(200, b"%PDF-1.4 made-up rate card", [("content-type", "application/pdf")])
        if mode == "logout":
            return answer(401, {"message": "unauthorized"})
        if mode == "down" and state.setdefault("n", 0) < 2:
            state["n"] += 1
            return answer(503, "<html>busy</html>")
        if mode == "page":
            return answer(200, "<html>login</html>")
        if path == "/api/pricing/fetchRecommendationsFilter":
            seller = 32207 if mode == "wrong" else 19170
            rows = [[{"styleId": 11, "sellerId": seller, "anchor": 499}, {"styleId": 12, "sellerId": seller}],
                    [{"styleId": 13, "sellerId": None}], []][body["pageIndex"]]
            return ok({"data": rows})
        if path == "/api/partners/vendorService/contract/v2/2297/STORE/19170/B2C_SELLER":
            return ok({"data": [] if mode == "nocontract" else [{"id": 555, "type": "B2C_SELLER"}]})
        if path == "/api/terms/search/v2/bulk":
            out = []
            for q in body:
                t = q["_type"]
                if t == "contractinfo":
                    out.append({"term": {"model": "" if mode == "nomodel" else "SOR"}})
                elif mode == "termfail" and t == "fixedfee":
                    out.append({"exception": {"code": 500, "message": "rate card service down"}})
                elif q.get("brand") == "B2" and t == "sellermarketing":
                    out.append({"exception": {"code": 704, "message": "no term"}})
                else:
                    out.append({"term": {"type": t, "brand": q.get("brand"), "value": len(out) + 1,
                                         "when": q.get("_when")}})
            if mode == "short":
                out = out[:-1]
            return ok(out)
        if path == "/api/pricing/settlement-pricing/view":
            if body["styleId"] == 404:
                return answer(400, {"statusMessage": "Style not found for seller"})
            return ok({"result": {"brand": "B1", "article": "A1", "articleTypeName": "Kurtas", "gender": "Women",
                                  "masterCategory": "Apparel", "articleLevel": "L2", "extra": "x"}})
        if path.startswith("/api/pricing/settlement-pricing/calculate/"):
            price = body.get("sellingPrice", 0)
            if mode == "flaky" and state.setdefault("n", 0) < 1:
                state["n"] += 1
                return ok({"result": {"rateCardType": "NORMAL", "fulfillmentBreakdowns": {}}})
            if mode == "nobreak":
                return ok({"result": {"fulfillmentBreakdowns": {"SJIT": {"gtaFee": 1}}}})
            fee = 0 if price < 300 else 20 if price < 512 else 45.5
            return ok({"result": {"rateCardType": "NORMAL", "fulfillmentBreakdowns": {"PPMP": {
                "gtaFee": fee, "commissionPercentage": 12.5, "fixedFee": 10, "settlementAmount": price - fee - 10}}}})
        if path == "/api/partners/rate-cards/ratecard/user":
            return ok({"data": [
                {"name": "Logistics & Other Charges Rate Card", "description": "Effective 1st Nov'26", "enabled": True,
                 "documentURL": f"{MP_BLOB}/rc/nov.pdf", "lastModifiedOn": 2},
                {"name": "Logistics & Other Charges Rate Card", "description": "Effective 1st Jan 2027", "enabled": True,
                 "documentURL": f"{MP_BLOB}/rc/jan.pdf", "lastModifiedOn": 3},
                {"name": "Logistics &  other charges rate card", "description": "Effective 15th Oct 26", "enabled": False,
                 "documentURL": f"{MP_BLOB}/rc/off.pdf"},
                {"name": "Commission Rate Card", "description": "Effective 1st Dec'26", "enabled": True,
                 "documentURL": f"{MP_BLOB}/rc/other.pdf"}]})
        if path == "/api/file-manager/getDownloadUrl":
            return answer(302, b"", [("location", q_url(u))])
        return answer(404, {"message": "Not Found"})
    return route


def q_url(u) -> str:
    target = dict(parse_qsl(u.query))["url"]
    return "https://blob.example.com/" + target.rsplit("/", 1)[-1]


def myntra_pricing() -> None:
    import importlib
    import time as real_time
    from datetime import date, datetime

    import curl_cffi.requests as cr

    from ultron.workings.portals import myntra as m
    from ultron.workings.portals import myntra_pricing as mp

    clock = {"t": 0.0}

    class Fixed(datetime):
        @classmethod
        def now(cls, tz=None):
            return cls.fromtimestamp(MP_T0 + clock["t"], tz)

    def sleep(s):
        clock["t"] += s

    saved = (real_time.sleep, real_time.time, real_time.monotonic, cr.Session)
    real_time.sleep, real_time.time, real_time.monotonic = sleep, lambda: MP_T0 + clock["t"], lambda: clock["t"]
    cr.Session = MpCurl  # type: ignore[assignment,misc]
    mp.datetime = Fixed  # type: ignore[misc]
    mp.THREADS = 1                     # one call at a time, so the recording is in the same order on every run
    state: dict = {}
    results: list = []

    def mode(name: str) -> None:
        state.clear()
        state["mode"] = name
        clock["t"] = 0.0

    saved_json = json.dumps({"savedAt": "2026-12-10T08:00:00Z", "cookies": [
        {"name": "at", "value": "A1", "domain": ".myntrainfo.com", "expires": 1797913800, "httpOnly": True}]})
    try:
        with Recorder(mpr_route(state)) as rec:
            p = mp.Pricing(m.MyntraPortal(m.parse_session(saved_json)), 19170)
            style = {"brand": "B1", "article": "A1", "articleTypeName": "Kurtas", "gender": "Women",
                     "masterCategory": "Apparel", "articleLevel": "L2"}
            mode("")
            step(results, "recommendations", lambda: p.recommendations(size=2))
            step(results, "contract", lambda: list(p.contract()))
            step(results, "terms batched", lambda: p.terms([{"_type": "fixedfee", "brand": b} for b in "WXYZE"], batch=2))
            step(results, "rate card", lambda: p.rate_card([("B1", "A1", "Women"), ("B2", "A2", "Men")], date(2026, 12, 1)))
            step(results, "style", lambda: p.style(11))
            step(results, "style unknown", lambda: p.style(404))
            step(results, "settlement", lambda: p.settlement_at(style, 450))
            step(results, "slabs", lambda: p.gt_slabs(style, top=700, step=100))
            step(results, "rate card pdf", lambda: (lambda r: [r[0], base64.b64encode(r[1]).decode()])(
                p.logistics_rate_card(date(2026, 12, 15))))
            step(results, "rate card pdf none", lambda: p.logistics_rate_card(date(2026, 10, 1)))
            mode("wrong")
            step(results, "recommendations wrong seller", lambda: p.recommendations(size=2))
            mode("nocontract")
            step(results, "no contract", lambda: p.contract())
            mode("nomodel")
            step(results, "no model", lambda: p.contract())
            mode("termfail")
            step(results, "term refused", lambda: p.terms([{"_type": "fixedfee", "brand": "B1"}]))
            mode("short")
            step(results, "terms short", lambda: p.terms([{"_type": "fixedfee", "brand": "B1"}]))
            mode("flaky")
            step(results, "settlement asked again", lambda: [p.settlement_at(style, 100), clock["t"]])
            mode("nobreak")
            step(results, "settlement no breakdown", lambda: [p.settlement_at(style, 100), clock["t"]])
            mode("logout")
            step(results, "logged out", lambda: p.style(11))
            mode("down")
            step(results, "down then up", lambda: [p.style(11), clock["t"]])
            mode("page")
            step(results, "page", lambda: [p.style(11), clock["t"]])
    finally:
        real_time.sleep, real_time.time, real_time.monotonic, cr.Session = saved  # type: ignore[assignment,misc]
        importlib.reload(mp)
        importlib.reload(m)
    save("myntra_pricing", rec.calls, results, {"time": MP_T0, "saved": saved_json})


# ------------------------------------------------------------------------------------------- AWB couriers

AWB_T0 = 1797309000                       # 15 Dec 2026 10:00 IST as epoch seconds


class AwbCurl:
    """curl_cffi's requests.Session for the recorder: the same calls, sent through httpx."""

    def __init__(self, **kw):
        self.client = httpx.Client(follow_redirects=True)

    def request(self, method, url, *, params=None, json=None, headers=None, data=None, timeout=None):
        return self.client.request(method, url, params=params, json=json, headers=headers, content=data,
                                   timeout=timeout)

    def close(self):
        self.client.close()


def awb_altcha(number: int, salt: str = "made-up-salt?expires=1") -> dict:
    import hashlib
    return {"algorithm": "SHA-256", "salt": salt, "maxnumber": 5000, "signature": "made-up-signature",
            "challenge": hashlib.sha256(f"{salt}{number}".encode()).hexdigest()}


def awb_route(state: dict) -> Route:
    bd_panel = ("<div id='AWB{a}'><div id='SHIP{a}'><table><tr><th>Status :</th><td> Shipment  Delivered </td></tr>"
                "<tr><th>Reference No</th><td>REF-{a}</td></tr><tr><th>From</th><td>SURAT</td></tr>"
                "<tr><th>To:</th><td>PUNE</td></tr><tr><th>Date of Delivery</th><td>14 Dec 2026</td></tr>"
                "<tr><td>no header</td></tr></table></div>"
                "<div id='SCAN{a}'><table><thead><tr><th>Location</th></tr></thead><tbody>"
                "<tr><td>SURAT</td><td>Shipment Picked Up</td><td>12 Dec 2026</td><td>18:05</td></tr>"
                "<tr><td>PUNE</td><td>Shipment  Delivered</td><td>14 Dec 2026</td><td>11:40</td></tr>"
                "<tr><td>short</td></tr></tbody></table></div></div>")

    def route(request: httpx.Request):
        u = urlsplit(str(request.url))
        q = dict(parse_qsl(u.query))
        host, path = u.netloc, u.path
        body = json.loads(request.read() or b"null")
        if host == "www.bluedart.com":
            nos = q["trackNo"].split(",")
            if "99999999999" in nos and len(nos) > 1:
                return answer(500, "<html>busy</html>")
            if nos == ["99999999999"]:
                return answer(403, "<html>denied</html>")
            html = "".join(bd_panel.format(a=a) for a in nos if a != "11111111111")
            if "22222222222" in nos:
                html = html.replace("<div id='AWB22222222222'>", "<div id='AWB22222222222'><p>empty</p>").split(
                    "<div id='SHIP22222222222'>")[0] + "</div>"
            return answer(200, f"<html><body>{html}</body></html>")
        if host == "dlv-api.delhivery.com":
            wbn = q["wbn"]
            if wbn == "195000000000002":
                return answer(200, {"data": [], "message": "Waybill not found"})
            if wbn == "195000000000003":
                state["dlv"] = state.get("dlv", 0) + 1
                if state["dlv"] <= 2:
                    return answer(503, "<html>busy</html>")
            return answer(200, {"data": [{
                "status": {"status": "PICKUP" if wbn == "195000000000003" else "In Transit",
                           "instructions": "Shipment picked up", "statusDateTime": "2026-12-13T09:15:00",
                           "statusType": "UD"},
                "referenceNo": "ORD-1", "origin": "Surat", "destination": "Delhi", "expectedDate": "2026-12-18",
                "orderType": "Pre-paid", "productType": "B2C", "currentFlow": "forward",
                "trackingStates": [{"label": "Picked", "scans": [
                    {"scanDateTime": "" if wbn == "195000000000003" else "2026-12-13T09:15:00", "scan": "Picked up",
                     "scannedLocation": "Surat_Hub", "scanNslRemark": "Shipment picked up"}]}]}]})
        if host == "ekartlogistics.com":
            if path == "/ekartlogistics-web":
                state["csrf"] = state.get("csrf", 0) + 1
                if state.get("mode") == "nocsrf":
                    return answer(200, "<html>no token</html>")
                return answer(200, f'<html><meta name="csrf-token" content="tok{state["csrf"]}"></html>',
                              [("set-cookie", f"sid=s{state['csrf']}; Path=/")])
            if request.headers.get("csrf-token") == "tok1" and state.get("mode") == "stale":
                return answer(205, b"")
            ids = body["tracking_ids"]
            out = {}
            for i in ids:
                if i.endswith("0"):
                    continue
                out[i] = {"sourceCity": "Surat", "destinationCity": "Mumbai", "expectedDeliveryDate": 1797568200000,
                          "shipmentTrackingDetails": [
                              {"date": 1797222600000, "statusDetails": "Shipment picked up", "city": "Surat"},
                              {"date": 1797298200000, "statusDetails": "Out for delivery", "city": "Mumbai"}]}
            if state.get("mode") == "down":
                return answer(502, "<html>bad gateway</html>")
            return answer(200, out)
        if host == "www.valmo.in":
            tid = q["tracking_id"]
            if tid == "VL0000000002":
                return answer(200, {"success": False, "message": "Invalid tracking id", "tracking": []})
            return answer(200, {"success": True, "expected_delivery_date": "2026-12-19", "tracking": [
                {"display_name": "Order Placed", "status": "ORDER_PLACED", "date": "2026-12-10 10:00:00",
                 "movement_type": "forward", "is_complete": True},
                {"display_name": "In Transit", "status": "IN_TRANSIT", "date": "2026-12-12 08:30:00",
                 "movement_type": "forward", "is_current": True, "is_complete": True,
                 "sub_status_list": [{"display_name": "Reached hub", "status": "HUB_IN", "date": "2026-12-12 07:00:00"}]},
                {"display_name": "Delivered", "status": "DELIVERED", "movement_type": "forward"}]})
        if host == "tracker.shadowfax.in":
            if path == "/":
                return answer(200, '<html><script src="main.0a1b2c3d.js"></script></html>')
            return answer(200, 'var e={sfxTrackStaticToken:"made-up-sfx-token",x:1}')
        if host == "saruman.shadowfax.in":
            awb = path.split("/")[-2]
            if request.headers.get("authorization") == "Token old-token":
                return answer(401, {"detail": "invalid token"})
            if awb == "SF000000002":
                return answer(404, {"message": "Order does not exist"})
            if awb == "SF000000003":
                return answer(200, {"order_details": {"type": "Rev", "order_id": "R-9"}, "data": []})
            return answer(200, {"order_details": {"type": "Rev", "final_status": "Picked", "remarks": "Picked from customer",
                                                  "exp_delivery_date": "2026-12-20", "order_id": "R-1"},
                                "data": [{"main_status": "Pickup", "sub_status": ["Out for pickup", "Picked"],
                                          "time": ["2026-12-13T10:00:00", "2026-12-13T14:20:00"]},
                                         {"main_status": "Created", "time": ["2026-12-12T09:00:00"]}]})
        if host == "altcha-api.xbees.in":
            return answer(200, awb_altcha(1234))
        if host == "www.xpressbees.com":
            if request.method == "POST":
                if body["awbNo"] == "14000000000002":
                    return answer(400, {"message": "Invalid AWB number"})
                return answer(200, {"domestic": [{"origin": "Surat", "destination": "Jaipur", "orderId": "XB-1",
                                                  "EDD": "Dec 19, 2026", "status": "In Transit"}]})
            awb = path.rsplit("/", 1)[-1]
            if awb == "14000000000002":
                return answer(200, {"data": []})
            return answer(200, {"orderId": "XB-1", "data": [
                {"shipmentDate": "Dec 14, 2026 16:12", "label": "In Transit", "location": "Ahmedabad", "isMilestone": True},
                {"shipmentDate": "18-04-2026, 22-04-2026", "label": "Picked Up", "location": "Surat"}]})
        return answer(404, {"message": "Not Found"})
    return route


def awb_couriers() -> None:
    import importlib
    import random
    import time as real_time

    from ultron.workings.awb_tracker import base, http_client, models, registry
    from ultron.workings.awb_tracker.couriers import xpressbees

    clock = {"t": 0.0}

    def sleep(s):
        clock["t"] += s

    saved = (real_time.sleep, real_time.time, real_time.monotonic, random.uniform, http_client.requests)
    real_time.sleep, real_time.time, real_time.monotonic = sleep, lambda: AWB_T0 + clock["t"], lambda: clock["t"]
    random.uniform = lambda a, b: 0.0
    http_client.requests = types_ns(Session=AwbCurl)
    state: dict = {}
    results: list = []

    def track(r) -> dict:
        d = r.to_dict()
        d.pop("fetched_at", None)
        return d

    try:
        with Recorder(awb_route(state)) as rec:
            reg = registry.CourierRegistry({"couriers": {}})
            step(results, "resolve", lambda: [getattr(reg.resolve_name(p, a), "name", None) for p, a in [
                ("Xpress Bees", None), ("delivery", None), ("VOLMO", None), ("DELHIVERY SURFACE", None),
                ("", "VL1234567890"), ("", "SF12345678"), ("", "MYSP1465289997"), ("", "12345678901"),
                ("", "195012345678901"), ("", "12345678901234"), ("unknown co", "abc"), ("BD", None)]])
            step(results, "alternatives", lambda: [reg.alternatives("R12345678", "SHADOWFAX"),
                                                   reg.alternatives("12345678901", ""), reg.alternatives("x")])
            step(results, "to_iso", lambda: [models.to_iso(v) for v in [
                None, "", 0, 1797309000, 1797309000123, "1797309000", "2026-12-15T10:00:00.123", "2026-12-15 10:00",
                "2026-12-15", "Jun 18, 2026 16:12", "jun 18, 2026", "15 Jul 2026 22:41", "15 Jul 2026", "05-12-2026 09:30",
                "05/12/2026", "5 December 2026", "5 December 2026, Saturday", "18-04-2026, 22-04-2026",
                "2026-12-15T10:00:00Z", "2026-12-15T10:00:00+05:30", "not a date"]])
            step(results, "altcha", lambda: xpressbees.solve_altcha(awb_altcha(77)))
            step(results, "altcha unsolved", lambda: xpressbees.solve_altcha({**awb_altcha(77), "maxnumber": 10}))
            bd = reg.get("BLUEDART")
            step(results, "bluedart many", lambda: [track(r) for r in bd.fetch_many(
                ["12345678901", "11111111111", "22222222222"])])
            step(results, "bluedart refused", lambda: track(bd.fetch("99999999999")))
            step(results, "bluedart many fallback", lambda: [track(r) for r in bd.fetch_many(
                ["12345678901", "99999999999"])])
            dl = reg.get("DELHIVERY")
            step(results, "delhivery", lambda: track(dl.fetch("195000000000001")))
            step(results, "delhivery missing", lambda: track(dl.fetch("195000000000002")))
            step(results, "delhivery retried, pickup time kept", lambda: track(dl.fetch("195000000000003")))
            ek = reg.get("EKART")
            step(results, "ekart one", lambda: track(ek.fetch("SDLC1234561")))
            step(results, "ekart many", lambda: [track(r) for r in ek.fetch_many(["SDLC1234562", "SDLC1234560"])])
            state["mode"] = "stale"
            ek2 = registry.CourierRegistry({}).get("EKART")
            state["csrf"] = 0
            step(results, "ekart stale token", lambda: track(ek2.fetch("SDLC1234563")))
            state["mode"] = "down"
            step(results, "ekart down", lambda: [track(r) for r in ek2.fetch_many(["SDLC1234564"])])
            state["mode"] = "nocsrf"
            ek3 = registry.CourierRegistry({}).get("EKART")
            step(results, "ekart no token", lambda: track(ek3.fetch("SDLC1234565")))
            state.clear()
            vm = reg.get("VALMO")
            step(results, "valmo", lambda: track(vm.fetch("VL0000000001")))
            step(results, "valmo invalid", lambda: track(vm.fetch("VL0000000002")))
            sf = reg.get("SHADOWFAX")
            step(results, "shadowfax", lambda: track(sf.fetch("SF000000001")))
            step(results, "shadowfax missing", lambda: track(sf.fetch("SF000000002")))
            step(results, "shadowfax no scans", lambda: track(sf.fetch("SF000000003")))
            sf2 = registry.CourierRegistry({"couriers": {"SHADOWFAX": {"token": "old-token"}}}).get("SHADOWFAX")
            step(results, "shadowfax token rotated", lambda: track(sf2.fetch("SF000000001")))
            xb = reg.get("XPRESSBEES")
            step(results, "xpressbees", lambda: track(xb.fetch("14000000000001")))
            step(results, "xpressbees invalid", lambda: track(xb.fetch("14000000000002")))
            step(results, "clock", lambda: clock["t"])
    finally:
        real_time.sleep, real_time.time, real_time.monotonic, random.uniform, http_client.requests = saved
        for mod in (http_client, base, registry):
            importlib.reload(mod)
    save("awb_couriers", rec.calls, results, {"time": AWB_T0})


def types_ns(**kw):
    import types
    return types.SimpleNamespace(**kw)


CASES = {"ajio": ajio, "erp": erp, "srm": srm, "slikk": slikk, "omsguru_returns": omsguru_returns,
         "myntra_api": myntra_api, "myntra_ads": myntra_ads, "flipkart": flipkart,
         "omsguru_stock": omsguru_stock, "services": services,
         "myntra_portal": myntra_portal, "github_output": github_output,
         "myntra_pricing": myntra_pricing, "awb_couriers": awb_couriers}


def main(names: list[str]) -> int:
    for name in names or list(CASES):
        CASES[name]()
        print(f"wire golden: {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
