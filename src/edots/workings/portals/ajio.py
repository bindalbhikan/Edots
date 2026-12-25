"""AJIO Seller Central client: login, returns (RTV) report, SPF tickets.

Login is the Reliance seller OAuth form (sellers.relianceretail.com): plain
username + password, no OTP. The portal home must be opened first, otherwise
the OAuth callback answers HTTP 500. The session lives in the `bff_session`
cookie on seller.ajio.com.

Ticket and return-order calls mirror the Quiry Suite browser tools
(ajio-ticket-followup.js, ajio-ticket-raise.js).
"""
from __future__ import annotations

import logging
import re
import time
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta, timezone
from urllib.parse import urljoin

from edots.core import http

from ..core.config import required

log = logging.getLogger(__name__)

BASE = "https://seller.ajio.com"
UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36")
IST = timezone(timedelta(hours=5, minutes=30))      # the portal's times
ASSIGNMENT_GROUP = "Primary_B2C"


# The seller's own AJIO ids are settings (GitHub secrets / .env), never in this public repo; read when used.
def pob_ids() -> list[str]:
    """AJIO_POB_IDS: the seller's POB ids, comma separated; the first is the main one (its tickets, the forms)."""
    return [x.strip() for x in required("AJIO_POB_IDS").split(",") if x.strip()]


def main_pob() -> str:
    return pob_ids()[0]


def store_name(pob_id: str) -> str:
    """AJIO_STORE_NAMES: each POB's store name as the Help Center shows it, `POB=name` pairs, comma separated."""
    pairs = (x.split("=", 1) for x in required("AJIO_STORE_NAMES").split(",") if "=" in x)
    return {k.strip(): v.strip() for k, v in pairs}.get(pob_id, "")


def sap_id() -> str:
    """AJIO_SAP_ID: the seller's SAP id (the listings call)."""
    return required("AJIO_SAP_ID")


def contact_no() -> str:
    """AJIO_CONTACT_NO: the seller contact number put on every ticket raised."""
    return required("AJIO_CONTACT_NO")


class AjioError(RuntimeError):
    pass


class AjioUnsure(AjioError):
    """A request that changes something failed after it may have reached AJIO (a 5xx answer, a read timeout):
    it may have been done. It is never sent again blindly; the portal is checked instead."""


class AjioClient:
    def __init__(self, username: str, password: str, timeout: int = 120):
        self.username, self.password, self.timeout = username, password, timeout
        self.s = http.client(timeout=timeout)
        self.s.headers.update({"User-Agent": UA, "Accept-Language": "en-US,en;q=0.9",
                               "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"})
        self.seller_id = ""

    # ------------------------------------------------------------ auth
    def login(self, attempts: int = 3) -> None:
        for attempt in range(1, attempts + 1):
            try:
                return self._login()
            except (AjioError, *http.FAILED) as exc:
                if attempt == attempts:
                    raise
                log.warning("AJIO login attempt %d failed: %s - retrying", attempt, exc)
                self.s.cookies.clear()
                time.sleep(5 * attempt)

    def _login(self) -> None:
        self.s.get(f"{BASE}/vmsui/", timeout=self.timeout)
        r = self.s.get(f"{BASE}/malekith/auth/login?returnTo=https%3A%2F%2Fseller.ajio.com%2Fvmsui%2F",
                       timeout=self.timeout)
        form = re.search(r'<form id="loginForm".*?</form>', r.text, re.S)
        if not form:
            raise AjioError(f"AJIO login page not found (landed on {str(r.url).split('?')[0]})")
        action = urljoin(str(r.url), re.search(r'action="([^"]+)"', form.group(0)).group(1))
        data = dict(re.findall(r'<input type="hidden" name="([^"]+)"\s+value="([^"]*)"', form.group(0)))
        data.update(username=self.username, password=self.password)
        # Redirects are followed by hand: following them would carry the Reliance
        # Origin header on to the AJIO callback, which then answers HTTP 500.
        r2 = self.s.post(action, data=data, timeout=self.timeout, follow_redirects=False,
                         headers={"Referer": str(r.url), "Origin": "https://sellers.relianceretail.com"})
        callback = r2.headers.get("location", "")
        if r2.status_code not in (301, 302, 303) or "seller.ajio.com" not in callback:
            txt = re.sub(r"\s+", " ", re.sub(r"<script.*?</script>|<[^>]+>", " ", r2.text, flags=re.S))
            raise AjioError(f"AJIO login rejected: {txt[:200]}")
        r3 = self.s.get(callback, timeout=self.timeout, follow_redirects=False,
                        headers={"Referer": "https://sellers.relianceretail.com/"})
        if r3.status_code >= 400:
            raise AjioError(f"AJIO login callback answered HTTP {r3.status_code}")
        self.s.get(f"{BASE}/vmsui/?_uap_callback=1", timeout=self.timeout)
        me = http.json_of(self.s.get(f"{BASE}/malekith/auth/me", timeout=self.timeout,
                                     headers={"X-Tenant": "AJIO", "Accept": "application/json"}))
        if not me.get("authenticated"):
            raise AjioError("AJIO login did not create a session (auth/me says not authenticated)")
        self.seller_id = me["data"]["id"]
        log.info("Logged in to AJIO Seller Central")

    @property
    def castellan(self) -> dict:
        return {"Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO",
                "X-Tenant-Id": "AJIO", "x-seller-id": self.seller_id}

    def _req(self, method: str, path: str, *, safe: bool | None = None, **kw) -> "http.Response":
        """Three tries (edots.core.retry, waits 3, 6 s); any other answer at once.

        A safe request (a GET, or a report download sent as a POST: safe=True) is tried again on a 5xx or a
        request error; the last 5xx answer is returned, a last request error raised. A request that changes
        something (a ticket, a comment, an attachment) is sent again only when it never reached AJIO
        (http.resend_on): after a 5xx or a read timeout AJIO may already have made it, so AjioUnsure is raised
        and the caller checks the portal instead of sending it twice (12 Dec 2026: a lost answer gave two tickets)."""
        from edots.core.retry import retry_call

        class ServerError(Exception):
            def __init__(self, r):
                super().__init__(f"HTTP {r.status_code}")
                self.response = r

        def once() -> "http.Response":
            r = self.s.request(method, BASE + path, timeout=self.timeout, **kw)
            if r.status_code >= 500:
                raise ServerError(r)
            return r

        what = f"{method} {path[:80]}"
        try:
            return retry_call(once, tries=3, wait=lambda n: 3 * n,
                              on=http.resend_on(method, (ServerError, *http.FAILED), safe=safe),
                              log=log, what=what, sleep=lambda s: time.sleep(s))
        except ServerError as last:
            if http.is_safe(method, safe):
                return last.response
            raise AjioUnsure(f"{what}: HTTP {last.response.status_code}; AJIO may have done it, not sent again") from None
        except http.NOT_SENT:
            raise                                   # never reached AJIO: nothing was done
        except http.FAILED as exc:
            if http.is_safe(method, safe):
                raise
            raise AjioUnsure(f"{what}: {type(exc).__name__} {exc}; AJIO may have done it, not sent again") from exc

    # ------------------------------------------------------------ returns report
    def rtv_reports(self, start: date, end: date, days: int = 30):
        """(from, to, xlsx bytes) per window; the portal allows at most 31 days per download."""
        cursor = start
        while cursor <= end:
            stop = min(cursor + timedelta(days=days - 1), end)
            blob = self.rtv_report(cursor, stop)
            if blob:
                yield cursor, stop, blob
            cursor = stop + timedelta(days=1)

    def rtv_report(self, start: date, end: date) -> bytes:
        """The Dropship RTV report (xlsx) for both POBs, by return created date (max 31 days)."""
        r = self._req("POST", f"/malekith/vision/v1/dropship/rtv/report/download?from={start}&to={end}",
                      safe=True, data="pobIds=" + "%2C".join(pob_ids()),
                      headers={"Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO",
                               "x-pob-id": main_pob(), "businessModel": "B2C",
                               "Content-Type": "application/x-www-form-urlencoded"})
        if r.status_code == 404 and "No records found" in r.text:
            return b""          # a window with no returns yet (e.g. just after midnight)
        if r.status_code != 200 or "spreadsheet" not in r.headers.get("content-type", ""):
            raise AjioError(f"RTV report download failed: HTTP {r.status_code} {r.text[:200]}")
        return r.content

    def credit_note_reports(self, start: date, end: date, days: int = 7):
        """(from, to, xlsx bytes) per window of the Credit Note Report; short windows, so no
        download comes near the portal's row limit."""
        cursor = start
        while cursor <= end:
            stop = min(cursor + timedelta(days=days - 1), end)
            blob = self.credit_note_report(cursor, stop)
            if blob:
                yield cursor, stop, blob
            cursor = stop + timedelta(days=1)

    def credit_note_report(self, start: date, end: date) -> bytes:
        """The Dropship Credit Note Report (xlsx) for both POBs, by forward invoice date: each credit
        note AJIO received (RECEIVING_DATE) against an invoice, REMARKS POSTING_COMPLETED or NEW."""
        r = self._req("POST", f"/malekith/vision/v1/dropship/credit_note/report/download?from={start}&to={end}",
                      safe=True, data="pobIds=" + "%2C".join(pob_ids()),
                      headers={"Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO",
                               "x-pob-id": main_pob(), "businessModel": "B2C",
                               "Content-Type": "application/x-www-form-urlencoded"})
        if r.status_code == 404 and "No records found" in r.text:
            return b""
        if r.status_code != 200 or "spreadsheet" not in r.headers.get("content-type", ""):
            raise AjioError(f"Credit note report download failed: HTTP {r.status_code} {r.text[:200]}")
        return r.content

    def order_report(self, start: date, end: date) -> bytes:
        """The Dropship order report (xlsx, "DropShipOrderReports") for both POBs (max 31 days). A window with no orders raises."""
        data = self.order_report_or_empty(start, end)
        if not data:
            raise AjioError(f"Order report {start} to {end}: no orders in it")
        return data

    def order_report_or_empty(self, start: date, end: date) -> bytes:
        """The same, b"" for a window with no orders (AJIO answers 404 "No records found")."""
        r = self._req("POST", f"/malekith/vision/v1/dropship/order/report/download?from={start}&to={end}",
                      safe=True, data="pobIds=" + "%2C".join(pob_ids()),
                      headers={"Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO",
                               "x-pob-id": main_pob(), "businessModel": "B2C",
                               "Content-Type": "application/x-www-form-urlencoded"})
        if r.status_code == 404 and "No records found" in r.text:
            return b""
        if r.status_code != 200 or "spreadsheet" not in r.headers.get("content-type", ""):
            raise AjioError(f"Order report download failed: HTTP {r.status_code} {r.text[:200]}")
        return r.content


    # ------------------------------------------------------------ announcements and score
    def _page(self, path: str, what: str, headers: dict | None = None, **params) -> dict:
        """The answer of a read-only call of the portal's own pages."""
        r = self._req("GET", path, params=params, headers={"Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO",
                                                           **(headers or {})})
        if r.status_code != 200:
            raise AjioError(f"AJIO {what}: HTTP {r.status_code} {r.text[:200]}")
        return http.json_of(r)

    def _result(self, path: str, what: str, headers: dict | None = None, **params):
        body = self._page(path, what, headers, **params)
        if not isinstance(body, dict) or body.get("result") is None:
            raise AjioError(f"AJIO {what}: the answer has no result")
        return body["result"]

    def profile(self) -> dict:
        """The seller's AJIO profile: id, defaultMargins (category), vendorBusinessDetails (businessModel)."""
        sellers = self._result("/malekith/nickfury/v1/sellers/profiles", "seller profile").get("sellers") or []
        if not sellers:
            raise AjioError("AJIO seller profile: the answer has no seller")
        return next((s for s in sellers if str((s.get("additionalInfo") or {}).get("tenant") or "").upper() == "AJIO"), sellers[0])

    def stores(self) -> list[dict]:
        """The seller's stores ("POB") as the portal lists them: id, storeName, businessModel."""
        d = self._page(f"/malekith/nickfury/v1/sellers/{self.profile()['id']}/work-places", "stores", workPlaceType="POB", page=0, size=100)
        if not d.get("content") or len(d["content"]) < (d.get("totalElements") or 0):
            raise AjioError(f"AJIO stores: read {len(d.get('content') or [])} of {d.get('totalElements')}")
        return d["content"]

    def announcements(self, size: int = 12, pages: int = 10) -> list[dict]:
        """The seller's "AJIO Announcement" page, newest first, `size` x `pages` at the most: id, subject, shortDesc (HTML),
        fromDate. AJIO addresses them by the categories in the seller's profile, so those are read first."""
        from ..core.shapes import AjioStory, check_rows
        mine = self.profile()
        models = {m for b in (mine.get("vendorBusinessDetails") or [])[:1] for m in b.get("businessModel") or []}
        user = "B2B_AND_B2C" if {"B2B", "B2C"} <= models else "B2B" if models == {"B2B"} else "B2C"
        names = dict.fromkeys(c for m in mine.get("defaultMargins") or [] for c in m.get("category") or [])
        if not names:
            raise AjioError("AJIO seller profile: no categories, so its announcements cannot be asked for")
        out: dict[str, dict] = {}
        for page in range(pages):
            got = check_rows(self._result("/malekith/mantis/newsfeed/v1/story", "announcements", page=page, size=size, user=user,
                                          category=",".join(names)), AjioStory, "AJIO announcement")
            fresh = {str(x["id"]): x for x in got if str(x["id"]) not in out}
            out.update(fresh)
            if len(got) < size or not fresh:
                break
        log.info("AJIO announcements for %s, %d categories: %d", user, len(names), len(out))
        return list(out.values())

    def seller_score(self, pob: str, back: int = 1) -> dict:
        """Dashboard > My Score of a store, for the cycle (26th to 25th) that ended `back` months ago: totalScore, and what it
        is made of (rtsBreachPercent, pickUpBreachPercent, cancelPercent, returnPercent, aql, totalSellerOrders ...)."""
        return self._result(f"/malekith/vision/v1/dashboard/sellerRating/{pob}/count", "seller score", {"businessModel": "B2C"}, phase=back)

    # ------------------------------------------------------------ listings
    def listings(self, status: str = "ACTIVE", size: int = 100) -> list[dict]:
        """Every B2C listing (one per size) as the portal's Inventory page reads it: jioCode, ean, sellerStyleCode,
        sellerSKU, tradeDiscount, product (size, color, mrp, style: brand, hsn ...). 100 a page is the most it gives. It
        holds no stock (pobATP is empty). Raises unless every listing was read."""
        rows: dict[str, dict] = {}
        total = None
        for _ in range(3):              # a listing added while reading moves the pages: read again and merge
            page = 0
            while True:
                r = self._req("GET", "/malekith/api/inventory/AJIO", headers={
                    "Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO"}, params={
                    "sellerId": self.seller_id, "page": page, "size": size, "sapId": sap_id(), "pobId": ",".join(pob_ids()),
                    "businessModel": "B2C", "productType": "STYLE", "status": status})
                if r.status_code != 200:
                    raise AjioError(f"AJIO listings: HTTP {r.status_code} {r.text[:200]}")
                result = http.json_of(r).get("result") or {}
                got = result.get("content") or []
                total = result.get("totalElements", total)
                rows.update((x["jioCode"], x) for x in got)
                page += 1
                if not got or result.get("last"):
                    break
            if total is not None and len(rows) >= total:
                break
        if not rows or len(rows) != total:
            raise AjioError(f"AJIO listings: read {len(rows)} of {total}")
        log.info("AJIO %s listings: %d", status, len(rows))
        return list(rows.values())

    def inventory_exports(self, brands: dict[str, str], wait_minutes: float = 20) -> dict[str, bytes]:
        """{brand id: the portal's own inventory Excel of its active listings, with both stores' stock} (Inventory >
        Download > Download Inventory Excel File). brands: id -> name. One asked for within the hour is taken (the portal
        refuses a second within 30 minutes), else all are asked for, then waited for (seconds, at times 13 minutes)."""
        head = {"Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO"}

        def batch(method: str, path: str = "", **kw) -> dict:
            r = self._req(method, f"/malekith/schmidt/v1/batch{path}", headers=head, **kw)
            if r.status_code not in (200, 201):
                raise AjioError(f"AJIO inventory export: HTTP {r.status_code} {r.text[:120]}")
            return http.json_of(r).get("result") or {}

        def jobs() -> list[dict]:
            return batch("GET", params={"identifier1": self.seller_id, "page": 0, "size": 20, "sort": "asc",
                                        "batchType": "SID"}).get("content") or []

        def wanted(brand_id: str) -> dict:
            return {"brandId": brand_id, "brand": brands[brand_id], "ean": "", "catalogueStatus": "", "status": "ACTIVE", "brickId": ""}

        since = (datetime.now(IST) - timedelta(hours=1)).strftime("%Y-%m-%dT%H:%M:%S")
        recent = [j for j in jobs() if str(j.get("createdDate")) >= since and j["status"] in ("INITIALIZED", "PROCESSING", "COMPLETED")]
        ids = {}
        for brand_id in brands:
            same = [j for j in recent if (j.get("batchInputs") or {}).get("stringInputMap") == wanted(brand_id)]
            job = max(same, key=lambda j: j["createdDate"]) if same else batch("POST", "/create-n-initiate", json={
                "identifier1": self.seller_id, "identifier2": "", "batchType": "SID",
                "batchInputs": {"fileInputs": [], "stringInputMap": wanted(brand_id)}})
            ids[job["id"]] = brand_id
        out: dict[str, bytes] = {}
        until = time.monotonic() + wait_minutes * 60
        while True:
            for job in jobs():
                brand_id = ids.get(job["id"])
                if brand_id is None or brand_id in out or job["status"] in ("INITIALIZED", "PROCESSING"):
                    continue
                file = ((job.get("result") or {}).get("success") or {}).get("resourceId")
                if job["status"] != "COMPLETED" or not file:
                    raise AjioError(f"AJIO inventory export {brands[brand_id]}: {job['status']}")
                r = self._req("GET", f"/malekith/lockjaw/v1/resources/{file}", headers=head)
                if r.status_code != 200 or r.content[:2] != b"PK":
                    raise AjioError(f"AJIO inventory export {brands[brand_id]}: download HTTP {r.status_code}")
                out[brand_id] = r.content
                log.info("AJIO inventory export %s: %d bytes", brands[brand_id], len(r.content))
            if len(out) == len(brands):
                return out
            if time.monotonic() > until:
                late = ", ".join(n for i, n in brands.items() if i not in out)
                raise AjioError(f"AJIO inventory export not ready after {wait_minutes:g} minutes: {late}")
            time.sleep(10)

    # ------------------------------------------------------------ tickets
    def ticket_list(self, start: date, end: date, size: int = 200) -> list[dict]:
        out, page, pages = [], 0, 1
        rng = f"{start:%Y/%m/%d}_{end:%Y/%m/%d}"
        while page < pages:
            r = self._req("GET", "/malekith/castellan/api/v1/tickets",
                          params={"page": page, "size": size, "sort": "desc", "ticketDateRange": rng},
                          headers=self.castellan)
            if r.status_code != 200:
                raise AjioError(f"Ticket list failed: HTTP {r.status_code} {r.text[:200]}")
            j = http.json_of(r)
            from ..core.shapes import AjioTicket, check_rows
            out += check_rows(j.get("result") or [], AjioTicket, "AJIO ticket", key="ticketId")
            pages = (j.get("page") or {}).get("totalPages") or 1
            page += 1
        return out

    def ticket_detail(self, ticket_id: str) -> dict | None:
        r = self._req("GET", f"/malekith/castellan/api/v1/tickets/{ticket_id}", headers=self.castellan)
        if r.status_code != 200:
            log.warning("Ticket %s detail: HTTP %s", ticket_id, r.status_code)
            return None
        result = (http.json_of(r) or {}).get("result")
        if result:
            from ..core.shapes import AjioTicketDetail, check_rows
            check_rows([result], AjioTicketDetail, "AJIO ticket detail", key="ticketId")
        return result

    def ticket_details(self, ids: list[str], workers: int = 4) -> list[dict]:
        """The details of the tickets that could be read, in the order of ids. A ticket not read is left out (and
        logged): a caller that needs them all compares the ids and names the missing ones."""
        with ThreadPoolExecutor(max_workers=workers) as pool:
            got = list(pool.map(self.ticket_detail, ids))
        missing = [i for i, t in zip(ids, got) if not t]
        if missing:
            log.warning("%d of %d ticket details not read: %s", len(missing), len(ids), ", ".join(missing[:10]))
        return [t for t in got if t]

    def comment(self, ticket_id: str, text: str) -> dict:
        """Post a comment. On a closed / resolved ticket this also re-opens it. When the answer is lost (AjioUnsure)
        the ticket is read: the comment found on it counts as posted, else AjioUnsure is raised (not sent twice)."""
        try:
            r = self._req("PUT", f"/malekith/castellan/api/v1/tickets/{ticket_id}/comment",
                          json={"comment": text}, headers=self.castellan)
        except AjioUnsure:
            if any(_plain(c.get("content")) == _plain(text)
                   for c in (self.ticket_detail(ticket_id) or {}).get("comments") or []):
                log.warning("Comment on %s: the answer was lost, but the comment is on the ticket", ticket_id)
                return {}
            raise
        if r.status_code not in (200, 201):
            raise AjioError(f"Comment on {ticket_id} failed: HTTP {r.status_code} {r.text[:200]}")
        return (http.json_of(r) or {}).get("result") or {}

    def attach(self, ticket_id: str, name: str, data: bytes, mime: str) -> list[dict]:
        """Add a file to a ticket (the Help Center's attach button: multipart "files", after the
        ticket is created). Returns the ticket's attachments. Not sent twice: a lost answer raises AjioUnsure."""
        r = self._req("POST", f"/malekith/castellan/api/v1/tickets/{ticket_id}/attachments",
                      files={"files": (name, data, mime)},
                      headers=self.castellan)
        if r.status_code not in (200, 201):
            raise AjioError(f"Attachment on {ticket_id} failed: HTTP {r.status_code} {r.text[:200]}")
        return ((http.json_of(r) or {}).get("result") or {}).get("attachments") or []

    def tickets_for_return(self, return_order: str) -> list[dict]:
        """Tickets already open for this return. 404 = none. Any other answer (session expired,
        server error) raises, so a ticket is never raised twice just because the check failed."""
        r = self._req("GET", f"/malekith/castellan/api/v1/tickets/return-order/{return_order}",
                      headers=self.castellan)
        if r.status_code == 404:
            return []
        if r.status_code != 200:
            raise AjioError(f"Ticket check for {return_order} failed: HTTP {r.status_code} {r.text[:200]}")
        result = (http.json_of(r) or {}).get("result")
        if isinstance(result, list):
            return result or [{"ticketId": "?"}]
        return [result] if isinstance(result, dict) and result else [{"ticketId": "?"}]

    def return_order(self, return_order: str, pob_id: str) -> dict | None:
        r = self._req("GET", f"/malekith/gamora/vms/v1/return-orders/{return_order}",
                      headers={"Accept": "application/json, text/plain, */*", "X-Tenant": "AJIO",
                               "x-pob-id": pob_id, "x-integration-type": "VMS_OMSGURU"})
        if r.status_code != 200:
            return None
        return (http.json_of(r) or {}).get("result")

    def return_tickets(self, return_order: str) -> list[dict]:
        """The tickets already open for this return (tickets_for_return), each with orderDetails, the item it
        claims: a ticket the check names without them is read (ticket_detail). A ticket whose item cannot be read
        stays without orderDetails, and claims_item counts it for every item of the return."""
        out = []
        for t in self.tickets_for_return(return_order):
            tid = str(t.get("ticketId") or "")
            if not (t.get("orderDetails") or t.get("orderDetail")) and tid not in ("", "?"):
                t = self.ticket_detail(tid) or t
            out.append(t)
        return out

    def create_spf(self, payload: dict) -> str:
        """An SPF ticket for one return item. When the answer is lost (AjioUnsure) the return's tickets are read:
        a ticket for this item counts as made, else AjioUnsure is raised (the next run checks again)."""
        try:
            r = self._req("POST", "/malekith/castellan/api/v1/tickets/spf", json=payload, headers=self.castellan)
        except AjioUnsure:
            od = payload.get("orderDetail") or {}
            made = claims_item(self.return_tickets(str(od.get("returnOrderId") or "")), od)
            if made:
                log.warning("SPF ticket for %s: the answer was lost, but AJIO made it (%s)",
                            od.get("returnOrderId"), ", ".join(made))
                return ", ".join(made)
            raise
        if r.status_code not in (200, 201):
            raise AjioError(f"SPF ticket create failed: HTTP {r.status_code} {r.text[:300]}")
        return str(((http.json_of(r) or {}).get("result") or {}).get("ticketId") or "?")

    def create_ticket(self, payload: dict) -> str:
        """A GENERAL ticket (Help Center > Raise New Ticket). When the answer is lost (AjioUnsure) today's tickets
        are read: one for the same order and sub issue counts as made, else AjioUnsure is raised."""
        try:
            r = self._req("POST", "/malekith/castellan/api/v1/tickets", json=payload, headers=self.castellan)
        except AjioUnsure:
            today = datetime.now(IST).date()
            made = [str(t["ticketId"]) for t in self.ticket_list(today - timedelta(days=1), today)
                    if str(t.get("orderId") or "") == str(payload.get("orderId") or "")
                    and str(t.get("subCategory") or "").upper() == str(payload.get("subIssueType") or "").upper()]
            if made:
                log.warning("Ticket for order %s: the answer was lost, but AJIO made it (%s)", payload.get("orderId"), made[0])
                return made[0]
            raise
        if r.status_code not in (200, 201):
            raise AjioError(f"Ticket create failed: HTTP {r.status_code} {r.text[:300]}")
        return str(((http.json_of(r) or {}).get("result") or {}).get("ticketId") or "?")


def _plain(text) -> str:
    """A comment as plain text, to compare (the portal stores some as HTML)."""
    t = re.sub(r"<[^>]+>", " ", str(text or "")).replace("&nbsp;", " ")
    return re.sub(r"\s+", " ", t).strip().casefold()


def _item_keys(return_item_id, jio_code, sku) -> set[str]:
    return {f"{k}:{v}" for k, v in (("id", return_item_id), ("jio", jio_code), ("sku", sku))
            if v not in (None, "") and str(v).strip()}


def item_keys(item: dict) -> set[str]:
    """What names a return order item (returnOrderItems of return_order; or an SPF payload's orderDetail)."""
    product = item.get("product") or {}
    return _item_keys(item.get("returnItemId"), product.get("itemCode") or item.get("jioCode"),
                      product.get("sellerSkuId") or item.get("skuId"))


def claims_item(tickets: list[dict], item: dict) -> list[str]:
    """The ids of the tickets that claim this return item: one whose orderDetails name the same item (return item
    id, JIO code or seller SKU), and one that names no item at all (it may be for any item of the return)."""
    want = item_keys(item)
    out = []
    for t in tickets:
        od = t.get("orderDetails") or t.get("orderDetail") or {}
        have = _item_keys(od.get("returnItemId"), od.get("jioCode"), od.get("skuId"))
        if not have or have & want:
            out.append(str(t.get("ticketId") or "?"))
    return out

PICKUP_NOT_DONE = "PICKUP NOT DONE / SHIPMENT NOT SCANNING"


def pickup_payload(order_id: str, subject: str, description: str, pob_id: str, email: str) -> dict:
    """Same body the Help Center form sends for ORDERS > PICKUP NOT DONE / SHIPMENT NOT SCANNING."""
    return {
        "assignmentGroup": ASSIGNMENT_GROUP,
        "description": description,
        "issueTitle": subject,
        "subIssueType": PICKUP_NOT_DONE,
        "orderId": order_id,
        "priority": "CRITICAL",
        "sellerContactNo": contact_no(),
        "sellerEmail": email,
        "storeName": store_name(pob_id),
        "issueType": "ORDERS",
        "pobId": pob_id,
        "fulfilmentType": "DROPSHIP",
        "tenant": "AJIO",
        "ticketType": "GENERAL",
    }


def spf_payload(ro: dict, item: dict, sub_issue: str, description: str, pob_id: str, email: str) -> dict:
    """Same body the portal (and ajio-ticket-raise.js) sends for one return item."""
    product = item.get("product") or {}
    return {
        "assignmentGroup": ASSIGNMENT_GROUP,
        "description": description,
        "issueTitle": f"Claiming SPF | Return Order ID: {ro.get('returnOrderId')}",
        "subIssueType": sub_issue,
        "orderId": ro.get("orderId"),
        "priority": "CRITICAL",
        "sellerContactNo": contact_no(),
        "sellerEmail": email,
        "storeName": store_name(pob_id),
        "issueType": "RETURNS",
        "pobId": pob_id,
        "fulfilmentType": "DROPSHIP",
        "tenant": "AJIO",
        "ticketType": "SPF",
        "orderDetail": {
            "customerOrderId": ro.get("salesOrderId"),
            "forwardPONumber": ro.get("forwardPONumber"),
            "forwardShipmentId": ro.get("forwardShipmentId"),
            "forwardInvoiceNumber": ro.get("forwardInvoiceNumber"),
            "forwardAwbNumber": ro.get("forwardAwbNumber"),
            "forwardInvoiceAmount": item.get("fwdInvoiceBasePrice"),
            "returnOrderId": ro.get("returnOrderId"),
            "returnAwbNumber": ro.get("trackingNumber"),
            "returnShipmentId": ro.get("returnShipmentId"),
            "productDescription": product.get("productDescription"),
            "jioCode": product.get("itemCode"),
            "ean": product.get("eanCode"),
            "skuId": product.get("sellerSkuId"),
            "quantity": item.get("returnQuantity"),
            "returnCarrier": ro.get("returnCarrier"),
            "forwardCarrier": ro.get("forwardCarrier"),
            "returnType": ro.get("returnType"),
            "returnCreationDate": ro.get("returnDate"),
            "returnItemId": item.get("returnItemId"),
        },
    }
