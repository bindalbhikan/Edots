"""Myntra partner portal: fetch the Seller_Orders_Report with a saved login session.

The portal login has a reCAPTCHA, so the bot never logs in. Someone logs in by hand in
Chrome and copies the login cookies (scripts/myntra/myntra_session.py saves them); the bot reuses
that session and, after each run, saves the cookies the portal renewed, which keeps it
alive. Telegram is told when it has expired. Where the session comes from, first found wins:
  1. the Telegram worker (KV myntra_session), read through /api/myntra-session/read
     (DASHBOARD_TOKEN): written by scripts/myntra/myntra_session.py and by every run
  2. MYNTRA_SESSION_JSON, or the file MYNTRA_SESSION_FILE (default myntra_session.json)

The session JSON may be:
  * {"savedAt": ..., "cookies": [{name, value, domain, expires, httpOnly, ...}]}
  * {"cookie": "a=1; b=2"} or the plain Cookie header text, or a whole "Copy as cURL"
    command from Chrome DevTools (no expiry date is known then).

Report flow, as the portal page does it (Reports > Operational Reports):
  POST /api/partners/report/jobs/schedule  {reportId: 4, queryParams: {...}}
  GET  /api/partners/report/jobs/search    until the job is COMPLETED -> successFile (CSV URL)
"""
from __future__ import annotations

import json
import logging
import re
import time
from urllib.parse import unquote
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from pathlib import Path

log = logging.getLogger(__name__)

API = "https://partnersapi.myntrainfo.com/api/partners"
PORTAL = "https://partners.myntrainfo.com"
# Every Myntra seller account and its partner id: the one list (docs/CENTRALISE.md), read by every Myntra working.
# EXIM = BINDAL EXIM PVT LTD (its OMSGuru channel was added on 23 Nov 2026; the Seller API already serves it).
SELLERS = {"MAIN": 19170, "DBCC": 32207, "FMCC": 35426, "EXIM": 109704}
# The accounts the portal workings run on, each with its own saved portal login. An account joins here once its
# login is saved (Connect on the dashboard, docs/apps/portal-logins.md): before that every working would stop on it.
# EXIM's login was saved on 23 Nov 2026 and it joined that day.
ACCOUNTS = {a: SELLERS[a] for a in ("MAIN", "DBCC", "FMCC", "EXIM")}
REPORT_ID = 4                       # Seller_Orders_Report
RETURNS_REPORT_ID = 12              # Seller_Returns_Report (same queryParams; one job = max 1 month)
# After a report is requested the portal refuses the same report for 15 minutes (coolDownPeriod).
# Its exact refusal text is not known yet, hence the loose match.
COOLDOWN_MINUTES = 16
# Myntra answers a request within the cooldown with "Internal server error while scheduling ..."
COOLDOWN = re.compile(r"cool|wait|minute|already|recent|frequent|too many|try again|later|"
                      r"internal server error|while schedul", re.I)
QUERY = {"storeId": 2297, "partnerType": "PPMP"}  # store MYNTRA; the PPMP report also holds SJIT / FBM lines
SJIT_RETURNS_REPORT_ID = 70         # SJIT_Customer_Returns_Report: SJIT / FBM returns with their core_item_id
# Reports asked for as another partner type than QUERY's (the portal adds partnerId / sellerType itself)
REPORT_PARTNER = {SJIT_RETURNS_REPORT_ID: "SJIT"}
HEADERS = {"Accept": "application/json", "X-Requested-With": "XMLHttpRequest",
           "x-myntra-app-name": "partners", "Origin": PORTAL, "Referer": f"{PORTAL}/Reports/ops-reports"}
# Akamai bot-manager cookies live for minutes or hours and are renewed by the server;
# they say nothing about when the login runs out
STORE_ID = 2297           # Myntra's own store in the pricing calls, the same for every account
NOT_LOGIN = re.compile(r"^(_abck|ak_bmsc|bm_\w+|_ga\w*|_gid|_gcl\w*)$")
# SPF claims (captured from the portal, Oct 2026)
SPF_API = "https://partnersapi.myntrainfo.com/api/spf"
SPF_BLOB = "https://myntrascmuistaticassets.blob.core.windows.net/spf-claims"
SPF_STATUSES = ("OPEN", "IN_REVIEW", "ACCEPT", "REJECT", "MANUAL", "INVOICE_CREATED", "INVOICE_INITIATED",
                "PAYMENT_INITIATED", "PAYMENT_COMPLETED", "AWAITING_SELLER_RESPONSE",
                "AWAITING_AGENT_RESPONSE", "CLOSED", "DISPUTED")
SPF_BULK_MAX = 500                  # "Upload Order IDs for SPF (Max 500)"
# The bulk claim file's one column per business model (the portal's RNR_SAMPLE_FILE / SJIT_RNR_SAMPLE_FILE)
SPF_BULK_COLUMN = {"PPMP": "OrderId", "SJIT": "FactCoreId"}
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
# job statuses that will never complete (INTERRUPTED seen on old jobs, Oct 2026)
FAILED = ("FAIL", "ERROR", "CANCEL", "REJECT", "INTERRUPT", "ABORT", "EXPIRE", "TIMEOUT")


class SessionExpired(RuntimeError):
    """The saved portal session is missing, invalid or logged out."""


class PortalDown(RuntimeError):
    """The portal itself failed (HTTP 5xx, its gateway's error page, "Internal server error"): not a logout. 11 Dec
    2026: a 503 / 504 page was read as "logged out" and MAIN / DBCC / FMCC reports and payments were left out. No answer
    at all (time-out, broken connection) counts too: 24 Dec 2026 one 60 s time-out left MAIN out of the SPF run."""


class PortalUnsure(PortalDown):
    """A call that changes something (a claim, a dispute, a reply, a grouping upload) was answered by PortalDown: a
    gateway 504 or "timed out" often comes after the portal did it. It is not sent again; the caller reads the
    portal instead (12 Dec 2026: a 504 on createRnrBulkTickets sent the bulk claim twice)."""


from ..core.shapes import PortalChanged  # noqa: E402,F401 - raised by checked_jobs, caught by callers


def checked_jobs(rows: list) -> list[dict]:
    """The report jobs of /report/jobs/search, each checked against core/shapes.MyntraJob; returned unchanged."""
    from ..core.shapes import MyntraJob, check_rows
    return check_rows(rows, MyntraJob, "Myntra report job")


@dataclass
class Session:
    cookies: list[dict]
    saved_at: datetime | None = None

    def expires(self) -> datetime | None:
        """When the login cookies run out (the earliest one), or None when unknown."""
        ends = [c["expires"] for c in self.cookies
                if isinstance(c.get("expires"), (int, float)) and c["expires"] > 0
                and c.get("httpOnly") and not NOT_LOGIN.match(c.get("name", ""))]
        return datetime.fromtimestamp(min(ends)) if ends else None


def _cookie_header(text: str) -> list[dict]:
    """Cookies from a Cookie header line, a "Copy as cURL" command, or the request headers
    copied from DevTools (a line "cookie" with the value on the next line)."""
    m = re.search(r"(?:-b|--cookie)\s+(['\"])(.*?)\1", text, re.S) or \
        re.search(r"(?im)^cookie[ \t]*\r?\n[ \t]*([^\r\n]+)", text) or \
        re.search(r"(?im)^[ \t]*cookie:\s*([^'\"\r\n]+)", text)
    raw = m.group(m.lastindex) if m else text
    out = []
    for part in raw.split(";"):
        name, sep, value = part.strip().partition("=")
        if sep and name:
            out.append({"name": name, "value": value, "domain": ".myntrainfo.com"})
    return out


def _local(iso) -> datetime | None:
    """An ISO time ("...Z" from a browser, or local) as a naive local datetime."""
    if not isinstance(iso, str) or not iso:
        return None
    t = datetime.fromisoformat(iso.replace("Z", "+00:00"))
    return t.astimezone().replace(tzinfo=None) if t.tzinfo else t


def parse_session(text: str) -> Session:
    text = (text or "").strip()
    if not text:
        raise SessionExpired("no Myntra session saved (MYNTRA_SESSION_JSON)")
    try:
        data = json.loads(text)
    except ValueError:
        data = None
    if isinstance(data, dict) and isinstance(data.get("cookies"), list):
        cookies = [c for c in data["cookies"] if "myntrainfo" in (c.get("domain") or "") and c.get("name")]
        return Session(cookies, _local(data.get("savedAt")))
    if isinstance(data, dict) and isinstance(data.get("cookie"), str):
        return Session(_cookie_header(data["cookie"]))
    cookies = _cookie_header(text)
    if not cookies:
        raise SessionExpired("Myntra session JSON not understood: expected cookies")
    return Session(cookies)


def from_worker(env, account: str = "MAIN") -> str:
    """The account's session last saved on the Telegram worker (by scripts/myntra/myntra_session.py or a run)."""
    url, token = env("DASHBOARD_URL"), env("DASHBOARD_TOKEN")
    if not url or not token:
        return ""
    from edots.core import http
    try:
        r = http.post(f"{url.rstrip('/')}/api/myntra-session/read", timeout=30, params={"account": account.lower()},
                      headers={"Authorization": f"Bearer {token}"})
    except http.FAILED as exc:
        log.warning("Myntra session not read from the worker: %s", exc)
        return ""
    if r.status_code != 200:
        log.info("No Myntra session on the worker (HTTP %s)", r.status_code)
        return ""
    return r.text


def save_to_worker(env, cookies: list[dict], account: str = "MAIN") -> bool:
    """Store the account's renewed cookies on the worker after a run, quietly (no Telegram message)."""
    url, token = env("DASHBOARD_URL"), env("DASHBOARD_TOKEN")
    if not url or not token or not cookies:
        return False
    from edots.core import http
    body = json.dumps({"savedAt": datetime.now().isoformat(timespec="seconds"), "source": "bot", "cookies": cookies})
    try:
        r = http.post(f"{url.rstrip('/')}/api/myntra-session", content=body, timeout=30,
                      params={"account": account.lower()},
                      headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
    except http.FAILED as exc:
        log.warning("Renewed Myntra session not saved: %s", exc)
        return False
    if not http.ok(r):
        log.warning("Renewed Myntra session not saved: HTTP %s", r.status_code)
    return http.ok(r)


def session_text(env, default_file: Path, account: str = "MAIN") -> str:
    """The account's session saved on the worker; for MAIN also MYNTRA_SESSION_JSON, else the
    content of MYNTRA_SESSION_FILE (default_file when unset)."""
    text = from_worker(env, account)
    if account != "MAIN":
        return text
    text = text or env("MYNTRA_SESSION_JSON")
    if not text:
        path = Path(env("MYNTRA_SESSION_FILE") or default_file)
        text = path.read_text(encoding="utf-8") if path.is_file() else ""
    return text


def _ts(ms) -> date | None:
    return datetime.fromtimestamp(ms / 1000).date() if ms else None


def query_for(report_id: int) -> dict:
    """The report request's queryParams without dates: QUERY, with the report's own partner type."""
    return {**QUERY, "partnerType": REPORT_PARTNER.get(report_id, QUERY["partnerType"])}


def job_range(job: dict, report_id: int = REPORT_ID) -> tuple[date, date] | None:
    """(first, last day) of a usable job of that report for the store: not failed, and
    requested after its last day (so that day was complete). None for any other job."""
    q = job.get("queryParams") or {}
    status = str(job.get("status") or "").upper()
    if job.get("reportId") != report_id or any(f in status for f in FAILED):
        return None
    if str(q.get("storeId")) != str(QUERY["storeId"]) or q.get("partnerType") != query_for(report_id)["partnerType"]:
        return None
    try:
        first, last = date.fromisoformat(q["reportStartDate"]), date.fromisoformat(q["reportEndDate"])
    except (KeyError, ValueError):
        return None
    created = _ts(job.get("createdOn"))
    return (first, last) if created and created > last else None


def exact_job(jobs: list[dict], report_id: int, start: date, end: date) -> dict | None:
    """Newest usable job of that report for exactly start..end (done or still running)."""
    fit = [j for j in jobs if job_range(j, report_id) == (start, end)]
    return max(fit, key=lambda j: j.get("createdOn") or 0) if fit else None


def no_orders(data: bytes) -> bool:
    """Whether an orders report is whole but holds no order: its header line and nothing after it. A file without
    that header is not one (an error text, a cut download)."""
    lines = [x for x in data.decode("utf-8-sig", "replace").splitlines() if x.strip()]
    head = {x.strip().strip('"').casefold() for x in lines[0].split(",")} if lines else set()
    return len(lines) == 1 and {"created on", "order status"} <= head


def covering_job(jobs: list[dict], report_id: int, start: date, end: date) -> dict | None:
    """Newest usable job of that report whose dates hold all of start..end (done or still running):
    a longer job (the 9 AM reports batch's 30 days) serves a shorter range, cut to it."""
    fit = [j for j in jobs if (r := job_range(j, report_id)) and r[0] <= start and r[1] >= end]
    return max(fit, key=lambda j: j.get("createdOn") or 0) if fit else None


def cut_orders(data: bytes, start: date, end: date) -> bytes:
    """The order lines of an orders report created from start to end (its "created on" column)."""
    import polars as pl

    from ..core.tables import read_text_csv
    df = read_text_csv(data, na_words=True)
    col = next((c for c in df.columns if str(c).strip().lower() == "created on"), None)
    if col is None:
        return data
    day = pl.col(col).str.slice(0, 10)
    return df.filter((day >= f"{start}") & (day <= f"{end}")).write_csv().encode("utf-8")


def _days(first: date, last: date) -> set[date]:
    return {first + timedelta(days=i) for i in range((last - first).days + 1)}


# Date columns of the Seller_Orders_Report (header case differs between downloads)
STAMP_COLUMNS = ("created on", "packed on", "fmpu date", "inscanned on", "shipped on", "delivered on",
                 "cancelled on", "rto creation date", "lost date", "return creation date")


def report_time(value: str) -> datetime | None:
    text = (value or "").strip()
    for fmt in ("%Y-%m-%d %H:%M:%S.%f", "%Y-%m-%d %H:%M:%S"):
        try:
            return datetime.strptime(text, fmt)
        except ValueError:
            pass
    return None


def data_stamp(text: str) -> datetime | None:
    """How fresh the data of a Seller_Orders_Report CSV is: the newest time in any of its date
    columns. Myntra builds the report from a copy of its data that is renewed about once a day
    (the copy runs to about 03:30 AM IST of its day), and the copy is renewed only after 07:00 AM:
    a report asked for on 6 Nov 2026 at 07:01 held 5 Nov only up to 03:28 (4 SJIT lines of 52)."""
    import csv
    import io
    newest = None
    for raw in csv.DictReader(io.StringIO(text)):
        row = {(k or "").strip().casefold(): v for k, v in raw.items()}
        for col in STAMP_COLUMNS:
            t = report_time(row.get(col, ""))
            if t and (newest is None or t > newest):
                newest = t
    return newest


COPY_CUT = 6   # hour: Myntra's data copy of a day runs to about 03:30 AM IST of it; a time after this is past any cut


def data_through(stamp: datetime | None, today: date | None = None) -> date | None:
    """The last day a report with that data time holds in full.

    A stamp before COPY_CUT may be the cut itself (copy of that day): only the day before is whole. A stamp later
    in a past day can only come from a copy cut the next morning, so that day is whole too: a quiet account (FMCC,
    EXIM) whose last event of yesterday was in the evening is complete, not "short" (10 Dec 2026: FMCC's newest
    event 9 Dec 21:11 was read as data only up to 8 Dec, and its daily reports failed). Today is never whole."""
    if not stamp:
        return None
    today = today or date.today()
    if stamp.hour >= COPY_CUT and stamp.date() < today:
        return stamp.date()
    return min(stamp.date(), today) - timedelta(days=1)


def last_page(rows: list, read: int, total, size: int) -> bool:
    """Whether a paged list is read to its end: an empty page; every one of `total` rows when the portal names its
    total; else a short page. A missing total never ends the list early (12 Dec 2026: `totalCount or 0` stopped after
    page 1, 500 of 1,500 tickets)."""
    if not rows:
        return True
    if total is not None:
        return read >= int(total)
    return len(rows) < size


def plan(jobs: list[dict], days: list[date]) -> tuple[list[dict], list[dict], list[date]]:
    """Which existing jobs give the wanted days: (completed jobs to download, newest first;
    jobs still running to wait for; days no job covers)."""
    jobs = sorted((j for j in jobs if job_range(j)), key=lambda j: j.get("createdOn") or 0, reverse=True)
    need = set(days)
    done, running = [], []
    for want_done in (True, False):
        for job in jobs:
            finished = str(job.get("status") or "").upper() == "COMPLETED" and bool(job.get("successFile"))
            if finished != want_done:
                continue
            got = need & _days(*job_range(job))
            if got:
                (done if finished else running).append(job)
                need -= got
    return done, running, sorted(need)


def is_report(content: bytes) -> bool:
    """A report file: a CSV with its heading line, or a packed one (zip, xlsx, gzip, xls). Not a web page or a JSON error."""
    if content[:2] in (b"PK", b"\x1f\x8b", b"\xd0\xcf"):
        return True
    text = content.lstrip(b"\xef\xbb\xbf \t\r\n")
    return text[:1] not in (b"", b"<", b"{", b"[") and b"," in text.split(b"\n", 1)[0]


class MyntraPortal:
    def __init__(self, session: Session, timeout: int = 60):
        from curl_cffi import requests as cr
        self.http = cr.Session(impersonate="chrome")
        for c in session.cookies:
            self.http.cookies.set(c["name"], c["value"], domain=c.get("domain") or ".myntrainfo.com",
                                  path=c.get("path") or "/")
        self.timeout = timeout

    # "Authorization could not be completed": a passing refusal of a login that works (9, 12 and 21 Nov 2026: MAIN
    # stopped in the middle of a run, minutes after the same login had downloaded a report, and the next run worked
    # with it unchanged). Asked again after these pauses before it counts as logged out; HTTP 401 / 403 and the login
    # page are a real logout at once.
    AUTH_RETRY_PAUSES = (10, 30, 60)
    DOWN_RETRY_PAUSES = (20, 60, 120)   # PortalDown: asked again after these pauses before the call fails

    def _call(self, method: str, path: str, *, safe: bool | None = None, **kw) -> dict:
        """One portal call. PortalDown is asked again after DOWN_RETRY_PAUSES only for a safe call (a GET, or a read
        sent as a POST: safe=True; http.is_safe); a call that changes something raises PortalUnsure instead, since
        the portal may have done it. A passing "Authorization could not be completed" (a refusal: nothing done) is
        asked again after AUTH_RETRY_PAUSES."""
        import time

        from edots.core.http import is_safe
        auth, down = list(self.AUTH_RETRY_PAUSES), list(self.DOWN_RETRY_PAUSES)
        while True:
            try:
                return self._call_once(method, path, **kw)
            except PortalDown as exc:
                if not is_safe(method, safe):
                    raise PortalUnsure(f"{exc}; the portal may have done it, not sent again") from exc
                # a gateway's 500 around a 400 is a refusal of what was asked: the same answer every time
                if not down or "failed with status: 400" in str(exc):
                    raise
                pause, why = down.pop(0), exc
            except SessionExpired as exc:
                if not auth or not str(exc).startswith("portal: ") or "could not be completed" not in str(exc):
                    raise
                pause, why = auth.pop(0), exc
            log.warning("Myntra portal %s: %s; asking again in %d s", path, why, pause)
            time.sleep(pause)

    def _call_once(self, method: str, path: str, **kw) -> dict:
        from curl_cffi.requests.exceptions import ConnectionError as NoConnection
        from curl_cffi.requests.exceptions import IncompleteRead, Timeout

        url = path if path.startswith("http") else f"{API}{path}"
        try:
            r = self.http.request(method, url, headers=HEADERS, timeout=self.timeout, **kw)
        except (Timeout, NoConnection, IncompleteRead) as exc:      # no answer: as passing as a 503
            raise PortalDown(f"portal gave no answer: {type(exc).__name__}") from exc
        if r.status_code in (401, 403):
            raise SessionExpired(f"portal answered HTTP {r.status_code}: logged out")
        try:
            from edots.core.http import json_of
            data = json_of(r)          # curl_cffi's answer, read by orjson
        except ValueError:
            if r.status_code >= 500:     # the gateway's own error page (503 / 504): the portal is down, not a logout
                raise PortalDown(f"portal down: HTTP {r.status_code}") from None
            # the login page comes back as HTML when the session has run out
            raise SessionExpired(f"portal answered HTTP {r.status_code} with a page, not data: logged out") from None
        status = data.get("status") or {}
        if r.status_code >= 400 or status.get("statusType") not in (None, "SUCCESS"):
            msg = status.get("statusMessage") or r.text[:200]
            if r.status_code >= 500 or re.search(r"internal server error|service unavailable|timed? ?out", str(msg), re.I):
                raise PortalDown(f"portal down: HTTP {r.status_code} {str(msg)[:200]}")
            if re.search(r"auth|login|session|unauthori", str(msg), re.I):
                raise SessionExpired(f"portal: {msg}")
            raise RuntimeError(f"Myntra portal {path}: HTTP {r.status_code} {msg}")
        return data

    def cookies(self) -> list[dict]:
        """The cookies as they are now: the portal renews its login tokens in its answers."""
        out: dict[str, dict] = {}
        for c in self.http.cookies.jar:
            if "myntrainfo" not in (c.domain or ""):
                continue
            # a cookie the portal set again (host partnersapi...) replaces the pasted copy (.myntrainfo.com)
            if c.name in out and (c.domain or "").startswith("."):
                continue
            out[c.name] = {"name": c.name, "value": c.value, "domain": c.domain, "path": c.path or "/",
                           "expires": c.expires or -1, "httpOnly": not NOT_LOGIN.match(c.name)}
        return list(out.values())

    def partner_id(self) -> int | None:
        """The seller account this login is for (the portal's boot data names its partner id)."""
        r = self.http.get(f"{API.rsplit('/', 1)[0]}/boot/partners", timeout=self.timeout,
                          headers={**HEADERS, "x-myntra-knuth": "yes"})
        if r.status_code != 200:
            return None
        m = re.search(r'"sellerId":\s*"?(\d+)', r.text) or re.search(r'"partnerId":\s*"?(\d+)', r.text)
        return int(m.group(1)) if m else None

    def check(self) -> None:
        """Raises SessionExpired when the saved session no longer works."""
        self._call("GET", "/report/jobs/getWaitingTime")

    def style_ratings(self, page_size: int = 100, max_pages: int = 500) -> tuple[dict[str, dict], int]:
        """(styleId -> {"ratings", "reviews", "average"}, the portal's totalCount or 0) of this account's lifetime
        ratings (Catalog > Product Rating: styleLifetimeTotalRatings / styleLifetimeTotalReviews /
        styleLifetimeAvgRating). A read sent as a POST (safe). The portal's pages are not stable (15 Dec 2026: two
        reads a few minutes apart gave 1,137 and 383 MAIN styles, a page repeating styles of another), so the list
        is read twice, in the portal's own order and by number of ratings, each page by page until a page comes back empty or short (a page of styles already
        seen does not end it), and the two are joined. Sorting by styleId is refused (400, every account, 25 Dec 2026). The caller compares the count with totalCount."""
        path = "/seller-performance/style/ratings"
        out: dict[str, dict] = {}
        total = 0

        def page(n: int, sort: tuple[str, str] | None) -> list:
            nonlocal total
            body = {"lowerRating": 0, "higherRating": 5, "pageNo": n, "pageSize": page_size}
            if sort:
                body |= {"sortBy": sort[0], "sortOrder": sort[1]}
            data = self._call("POST", path, safe=True, json=body)
            total = max(total, int((data.get("status") or {}).get("totalCount") or 0))
            return list(data.get("data") or [])

        def read(sort: tuple[str, str] | None) -> None:
            first = page(0, sort)
            n0 = 0
            if not first:                     # the pages count from 1
                n0, first = 1, page(1, sort)
            batch, n = first, n0
            while True:
                for r in batch:
                    sid = str(r.get("styleId") or "").strip()
                    if sid and sid not in out:
                        out[sid] = {"ratings": r.get("styleLifetimeTotalRatings"),
                                    "reviews": r.get("styleLifetimeTotalReviews"),
                                    "average": r.get("styleLifetimeAvgRating")}
                if len(batch) < page_size or n - n0 >= max_pages or (total and len(out) >= total):
                    return
                n += 1
                batch = page(n, sort)

        read(None)
        if not total or len(out) < total:
            sort = ("styleLifetimeTotalRatings", "DESC")
            try:
                read(sort)
            except SessionExpired:
                raise
            except Exception as exc:  # noqa: BLE001 - an order the portal does not take: read again without one
                log.warning("Myntra style ratings sorted by %s failed (%s)", sort[0], exc)
                read(None)
        return out, total

    def announcements(self, size: int = 50, pages: int = 4) -> list[dict]:
        """Myntra's announcements to this account, the newest `size` x `pages` at the most (Dashboard > Notifications):
        id, priority, activationDate, expiryDate, createdOn, misc {title, content}."""
        from ..core.shapes import MyntraAnnouncement, check_rows
        out: dict[str, dict] = {}
        for page in range(pages):
            d = self._call("GET", "/notifications/announcements", params={"start": page * size, "fetchSize": size})
            got = check_rows(d.get("data") or [], MyntraAnnouncement, "Myntra announcement")
            fresh = [r for r in got if str(r["id"]) not in out]
            out.update((str(r["id"]), r) for r in fresh)
            if not fresh or last_page(got, len(out), (d.get("status") or {}).get("totalCount"), size):
                break
        return list(out.values())

    def tier_overview(self) -> dict:
        """Fulfilment, returns, cancellations and regional utilisation against the seller tier (Dashboard)."""
        return self._call("GET", f"{API.rsplit('/', 1)[0]}/seller-dashboard/seller-tier/overview")

    def scorecard(self) -> dict:
        """The quarterly seller scorecard: evalQuarter, totalStars, finalSellerTier. The portal's page also sends a
        `param` whose value is not known here, so the portal may refuse this."""
        return self._call("GET", "/seller-performance/dashboard")

    def otc(self, warehouse_id, trip: str) -> list[dict]:
        """The one-time codes the courier asks for at a warehouse (Orders > OTC page): trip PICKUP
        (forward pickup) or RETURN (return handover). One entry per courier: courierCode (MYS / MYE),
        otc (None when the courier has no trip today) and its status message."""
        data = self._call("GET", f"{API.rsplit('/', 1)[0]}/location/otc",
                          params={"warehouse": warehouse_id, "trip": trip})
        return [{"courier": o.get("courierCode"), "otc": o.get("otc"),
                 "message": (o.get("status") or {}).get("statusMessage")} for o in data.get("otcDetails") or []]

    def payment_history(self, start: date, end: date, kind: str = "TOTAL", size: int = 100) -> list[dict]:
        """Every payout (UTR) paid start..end (Payments > Payment Summary): paymentDate, utrNumber,
        amount, yearMonth, adviceId and utrDetailsLink, a signed link to the line-level CSV.
        kind TOTAL | PREPAID | POSTPAID. Taken from the QUIRY payment export tool."""
        out: list[dict] = []
        page = 0
        while True:
            from edots.core.retry import retry_call

            def one_page(page=page):
                return self._call("GET", "/report/summary/payment-history",
                                  params={"fromDate": f"{start}", "toDate": f"{end}", "type": kind,
                                          "pageNo": page, "pageSize": size}).get("data") or {}

            def tries(exc: BaseException) -> int:   # Myntra's own gateway timing out (504, 17 Nov 2026): again
                passing = not isinstance(exc, SessionExpired) and re.search(r"status: 5\d\d|timed? ?out", str(exc), re.I)
                return 3 if passing else 1

            d = retry_call(one_page, tries=tries, wait=lambda n: 15 * n, on=(RuntimeError,), log=log,
                           what=f"Myntra payment history page {page}", sleep=lambda s: time.sleep(s))
            from ..core.shapes import MyntraPayout, check_rows
            got = check_rows(d.get("payments") or [], MyntraPayout, "Myntra payout", key="utrNumber")
            out += got
            page += 1
            if last_page(got, len(out), d.get("totalElements"), size) or page >= (d.get("totalPages") or page + 1):
                return out

    def invoices(self, start: date, end: date, size: int = 100) -> list[dict]:
        """Every invoice, credit note and debit note Myntra issued to this account start..end (Reports > Invoicer,
        captured 11 Dec 2026). No sub type filter: the portal's screen sends one and so leaves out the return pickup
        (rvpSellerInvoice) invoices. Each: invoiceNumber, documentType, serviceType, invoiceSubType, totalAmount
        (with GST), invoiceDate, originalInvoiceNumber, isInvoicePdfAvailable."""
        from ..core.shapes import MyntraInvoice, check_rows
        out: list[dict] = []
        page = 1
        while True:
            d = self._call("POST", "/report/invoicing/getInvoice/", safe=True, json={
                "invoiceNumber": [], "invoiceFromDate": f"{start}", "invoiceToDate": f"{end}", "documentType": [],
                "serviceType": [], "invoiceSubType": [], "pageNo": page, "pageSize": size})
            got = check_rows(d.get("results") or [], MyntraInvoice, "Myntra invoice", key="invoiceNumber")
            out += got
            if last_page(got, len(out), d.get("totalCount"), size):
                return out
            page += 1

    def invoice_pdf(self, invoice_number: str) -> bytes:
        """The invoice's PDF: the portal gives a signed blob link (getDownloadableLinkForInvoice), read at once."""
        d = self._call("GET", "/report/invoicing/sellerInvoice/getDownloadableLinkForInvoice",
                       params={"invoiceNumber": invoice_number})
        link = d.get("fileDownloadPath")
        if d.get("statusType") != "SUCCESS" or not link:
            raise RuntimeError(f"Myntra invoice {invoice_number}: no PDF link ({str(d.get('statusMessage'))[:80]})")
        r = self.http.get(link, timeout=self.timeout)
        if r.status_code != 200 or not r.content.startswith(b"%PDF"):
            raise RuntimeError(f"Myntra invoice {invoice_number}: PDF answered HTTP {r.status_code}")
        return r.content

    def payment_advices(self) -> dict[str, list]:
        """utrNumber -> advice ids of the payouts the dashboard still shows (Last Payment)."""
        out: dict[str, list] = {}
        for d in self._call("GET", "/report/summary/last-payment").get("data") or []:
            for p in (d.get("prepaid") or []) + (d.get("postpaid") or []):
                if p.get("adviceId") and p.get("utrNumber"):
                    out.setdefault(p["utrNumber"], []).append(p["adviceId"])
        return out

    def payment_breakup(self, advice_id, size: int = 500) -> list[dict]:
        """The line-level rows of one payment advice, from the API (used when the CSV link is broken)."""
        rows, page = [], 0
        while True:
            d = self._call("GET", "/report/summary/last-payment/breakup",
                           params={"page_number": page, "page_size": size,
                                   "paymentAdvisorId": advice_id}).get("data") or {}
            rows += [{"adviceId": advice_id, **c} for c in d.get("content") or []]
            if d.get("last") is not False:
                return rows
            page += 1

    def jobs(self, size: int = 50, start: int = 0) -> list[dict]:
        return checked_jobs(self._call("GET", "/report/jobs/search",
                                       params={"fetchSize": size, "sortBy": "id", "sortOrder": "desc", "start": start}
                                       ).get("data") or [])

    def all_jobs(self, page: int = 500) -> list[dict]:
        """The account's whole report job history, newest first (MAIN had 2,169 jobs back to
        Jan 2024 on 28 Oct 2026; reports of a year ago still download)."""
        out: list[dict] = []
        while True:
            got = self.jobs(page, len(out))
            out += got
            if len(got) < page:
                return out

    def schedule(self, start: date | None, end: date | None, report_id: int = REPORT_ID,
                 cooldown_wait: int = COOLDOWN_MINUTES) -> dict:
        """Request a report job. The portal refuses the same report again for 15 minutes after
        a request (coolDownPeriod); such a refusal is waited out once, up to cooldown_wait minutes.
        start / end None: a snapshot report (Seller_Listings_Report, ...), asked for without dates."""
        from edots.core.retry import retry_call
        dates = {"reportStartDate": f"{start}", "reportEndDate": f"{end}"} if start else {}
        body = {"reportId": report_id, "queryParams": {**query_for(report_id), **dates}}

        def tries(exc: BaseException) -> int:
            cooldown = cooldown_wait and not isinstance(exc, SessionExpired) and COOLDOWN.search(str(exc))
            return 2 if cooldown else 1

        # safe: a second report job changes no seller data (at worst the portal's cooldown refuses it)
        data = retry_call(lambda: self._call("POST", "/report/jobs/schedule", safe=True, json=body).get("data") or [],
                          tries=tries, wait=lambda n: cooldown_wait * 60, on=(RuntimeError,), log=log,
                          what=(f"Report {report_id} request (a cooldown refusal waits {int(cooldown_wait)} min)"
                                if cooldown_wait else f"Report {report_id} request (no cooldown wait)"),
                          sleep=lambda s: time.sleep(s))
        if not data:
            raise RuntimeError("Myntra portal did not return the scheduled report job")
        log.info("Report %s job %s scheduled for %s..%s", report_id, data[0].get("id"), start, end)
        return data[0]

    def _wait(self, job: dict, deadline: float, poll_seconds: int) -> dict:
        # Another report may have used the shared wait budget. Refresh a queued job before
        # deciding it timed out: the scheduling response can be forty minutes out of date.
        if str(job.get("status") or "").upper() != "COMPLETED":
            job = next((j for j in self.jobs() if j.get("id") == job.get("id")), job)
        while True:
            status = str(job.get("status") or "").upper()
            if status == "COMPLETED" and job.get("successFile"):
                return job
            if any(f in status for f in FAILED):
                raise RuntimeError(f"Myntra report job {job.get('id')} {status}: {job.get('statusMessage')}")
            if time.time() > deadline:
                raise RuntimeError(f"Myntra report job {job.get('id')} not ready in time ({status})")
            log.info("Myntra report job %s: %s, waiting", job.get("id"), status or "?")
            time.sleep(poll_seconds)
            job = next((j for j in self.jobs() if j.get("id") == job.get("id")), job)

    def download(self, job: dict) -> tuple[str, bytes]:
        """(name, content) of a finished job's report. An answer that is not the file (HTTP 5xx, none at all, or a page with HTTP 200 in
        its place) is passing: asked again after DOWN_RETRY_PAUSES. 29 Dec 2026: EXIM's got a 503 at 1 PM, and MAIN's, read half an hour
        before, came as 2,827 bytes at 5 PM; each time that account's December was left out."""
        from curl_cffi.requests.exceptions import ConnectionError as NoConnection
        from curl_cffi.requests.exceptions import IncompleteRead, Timeout

        from edots.core.retry import retry_call
        url, pauses = job["successFile"], self.DOWN_RETRY_PAUSES
        what = f"Myntra report {job.get('id')} download"

        def once() -> bytes:
            # the blob itself is private: the portal answers with a redirect to a signed link
            try:
                r = self.http.get(f"{API.rsplit('/', 1)[0]}/file-manager/getDownloadUrl", params={"url": url},
                                  headers=HEADERS, timeout=300, allow_redirects=True)
            except (Timeout, NoConnection, IncompleteRead) as exc:
                raise PortalDown(f"{what} failed: {type(exc).__name__}") from exc
            if r.status_code >= 500 or (r.status_code == 200 and not is_report(r.content)):
                raise PortalDown(f"{what} failed: HTTP {r.status_code}, {len(r.content)} bytes that are no report")
            if r.status_code != 200:
                raise RuntimeError(f"{what} failed: HTTP {r.status_code}")
            return r.content

        content = retry_call(once, tries=len(pauses) + 1, wait=lambda n: pauses[min(n, len(pauses)) - 1], on=(PortalDown,), log=log, what=what,
                             sleep=lambda s: time.sleep(s))
        name = url.rsplit("/", 1)[-1].split("?")[0] or f"Seller_Orders_Report_{job.get('id')}.csv"
        log.info("Myntra report %s downloaded (%d bytes)", name, len(content))
        return name, content

    def style_list(self, wait_minutes: int = 10) -> bytes:
        """The account's style list CSV (Offers & Promo > Pricing > Generate Style List): brand, article type, ARTICLE NO,
        COLOR, STYLE ID, MRP. Today's finished one, else a new one is generated. Read only: it changes no price."""
        import gzip
        import time

        from edots.core.retry import retry_call
        base, kind = f"{API.rsplit('/', 1)[0]}/pricing", "BulkDownloadSeller"

        def ask(method: str, path: str, **kw):
            def once():
                r = self.http.request(method, f"{base}{path}", headers=HEADERS, timeout=300, **kw)
                if r.status_code >= 500:        # 502 / 503 for some seconds (3 Dec 2026)
                    raise ConnectionError(f"Myntra style list: HTTP {r.status_code}")
                return r
            r = retry_call(once, tries=4, wait=lambda n: 10 * n, on=(OSError,), log=log, what="Myntra style list")
            if r.status_code in (401, 403):
                raise SessionExpired(f"portal answered HTTP {r.status_code}: logged out")
            if r.status_code != 200:
                raise RuntimeError(f"Myntra style list: HTTP {r.status_code}")
            return r

        def first(r) -> dict:
            return next(iter(r.json().get("data") or []), {})

        job = first(ask("POST", "/jobtracker/job/filterjobs", json={"pageIndex": 0, "pageSize": 1, "types": [kind]}))
        if not (job.get("successFileName") and _ts(job.get("createdOn")) == date.today()):
            job = first(ask("GET", f"/triggerDownloadStyles/{STORE_ID}/{kind}"))
        until = time.monotonic() + wait_minutes * 60
        while not (job.get("status") == "COMPLETED" and job.get("successFileName")):
            if not job.get("id") or job.get("status") in ("FAILED", "INTERRUPTED", "HALTED") or job.get("errorFileName"):
                raise RuntimeError(f"Myntra style list: job {job.get('status')}")
            if time.monotonic() > until:
                raise RuntimeError(f"Myntra style list not ready after {wait_minutes} minutes")
            time.sleep(10)
            job = first(ask("GET", f"/jobtracker/job/{job['id']}")) or job
        data = ask("GET", "/jobtracker/download", params={"jobId": job["id"], "fileType": "success-file"}).content
        if data[:2] == b"\x1f\x8b":             # the file itself is gzipped
            data = gzip.decompress(data)
        if b"STYLE ID" not in data[:500] or data.count(b"\n") < 2:
            raise RuntimeError("Myntra style list: no styles in the file")
        log.info("Myntra style list %s: %d bytes", job["id"], len(data))
        return data

    def ensure(self, report_id: int, start: date, end: date, fresh: bool = False) -> dict:
        """A job of that report for exactly start..end: an existing one (done or running), else a
        new request (a cooldown refusal is waited out). fresh: always a new request (a later
        exact_job / ensure then finds this newest job)."""
        job = None if fresh else exact_job(self.jobs(100), report_id, start, end)
        if job:
            log.info("Report %s for %s..%s already on the portal (job %s, %s)",
                     report_id, start, end, job.get("id"), job.get("status"))
            return job
        return self.schedule(start, end, report_id)

    def collect(self, job: dict, wait_minutes: int = 40, poll_seconds: int = 30) -> tuple[str, bytes]:
        """(file name, CSV bytes) of the job once it is done."""
        job = self._wait(job, time.time() + wait_minutes * 60, poll_seconds)
        return self.download(job)

    def collect_or_regenerate(self, job: dict, wait_minutes: int = 45) -> tuple[str, bytes]:
        """collect(); when an existing (often old) job will not download - failed, expired link -
        the same report is asked for again (cooldown waited out) and the new job collected."""
        try:
            return self.collect(job, wait_minutes)
        except SessionExpired:
            raise
        except Exception as exc:  # noqa: BLE001
            q = job.get("queryParams") or {}
            start, end = date.fromisoformat(q["reportStartDate"]), date.fromisoformat(q["reportEndDate"])
            log.warning("Report job %s not downloaded (%s): asking for it again", job.get("id"), exc)
            new = self.schedule(start, end, job.get("reportId") or REPORT_ID)
            return self.collect(new, wait_minutes)

    def request(self, days: list[date]) -> dict | None:
        """Make sure a report for `days` exists or is on its way: schedules one only for the
        days no completed or running job covers. The new job, or None when nothing was needed."""
        _, _, missing = plan(self.jobs(), days)
        return self.schedule(missing[0], missing[-1]) if missing else None

    def reports(self, days: list[date], extra_from: date | None = None, wait_minutes: int = 20,
                poll_seconds: int = 30, ask: bool = True) -> tuple[list[tuple[str, bytes]], set[date]]:
        """(report files newest first, days they cover) for `days`. Reports already on the
        portal are used first; a report that cannot be downloaded, or days no report covers,
        get a new report, which is waited for. Completed reports from extra_from on are read
        too (cancellations of older orders), but never requested for.
        ask=False: nothing is ever asked for (owner, 14 Dec 2026: the 9 AM reports batch asks for every
        report, the workings only read them). Days no report covers first wait (within wait_minutes) for
        the job the batch asked for; days still not covered, or held only in part by the report used,
        are left out of the days returned, for the caller to name."""
        deadline = time.time() + wait_minutes * 60
        jobs = self.jobs()
        done, running, missing = plan(jobs, days)
        while missing and not ask and not running and time.time() < deadline:
            log.info("No report covers %s yet: waiting for the one the daily reports run asks for", missing[0])
            time.sleep(poll_seconds)
            jobs = self.jobs()
            done, running, missing = plan(jobs, days)
        got: list[tuple[dict, tuple[str, bytes]]] = []
        stamps: dict[object, datetime | None] = {}

        def full_days(job: dict, file: tuple[str, bytes]) -> set[date]:
            # a job's days count only up to the day its data holds in full (see data_stamp)
            stamps[job.get("id")] = stamp = data_stamp(file[1].decode("utf-8-sig", "replace"))
            through = data_through(stamp)
            wanted = _days(*job_range(job))
            full = {d for d in wanted if through and d <= through}
            if stamp is None:
                log.warning("Report job %s has no line with a date: %d bytes that start %r", job.get("id"), len(file[1]), file[1][:60])
            if full != wanted:
                log.warning("SJIT report job %s (%s..%s) holds data only up to %s: %s not complete",
                            job.get("id"), *job_range(job), stamp, ", ".join(f"{d}" for d in sorted(wanted - full)))
            return full

        covered: set[date] = set()
        for job in done:
            try:
                got.append((job, self.download(job)))
                covered |= full_days(*got[-1])
            except Exception as exc:  # noqa: BLE001 - asked for again below
                log.warning("Existing SJIT report not usable: %s", exc)
        waiting = set().union(*(_days(*job_range(j)) for j in running)) if running else set()
        missing = sorted(set(days) - covered - waiting)
        asked = bool(missing) and ask
        if missing and not ask:
            log.warning("No report from the 9 AM reports batch covers %s..%s: left out (nothing is asked for)",
                        missing[0], missing[-1])
        if asked:
            running.append(self.schedule(missing[0], missing[-1]))
        deadline = max(deadline, time.time() + 60) if not ask and not asked else time.time() + wait_minutes * 60
        for job in running:
            job = self._wait(job, deadline, poll_seconds)
            got.append((job, self.download(job)))
            covered |= full_days(*got[-1])
        missing = sorted(set(days) - covered)
        if missing and not asked and ask:
            # a report reused turned out to hold old or short data: one new request
            job = self._wait(self.schedule(missing[0], missing[-1]), time.time() + wait_minutes * 60, poll_seconds)
            got.append((job, self.download(job)))
            covered |= full_days(*got[-1])
        if extra_from and extra_from < days[0]:
            # the newest report per earlier day, only as many as needed
            used = {j.get("id") for j, _ in got}
            older = sorted(_days(extra_from, days[0] - timedelta(days=1)) - covered)
            for job in plan([j for j in jobs if j.get("id") not in used], older)[0]:
                try:
                    got.append((job, self.download(job)))
                except Exception as exc:  # noqa: BLE001 - only extra cancellations
                    log.warning("Older SJIT report skipped: %s", exc)
        # newest data first (not newest request: a report asked for early can hold older data)
        got.sort(key=lambda g: (stamps.get(g[0].get("id")) or datetime.min, g[0].get("createdOn") or 0), reverse=True)
        return [f for _, f in got], covered

    # ------------------------------------------------------------ SPF claims (Support > Seller Protection Fund)

    def spf_tickets(self, model: str = "PPMP", page_size: int = 500, tries: int = 3,
                    since: datetime | None = None) -> list[dict]:
        """Every SPF ticket of the account, any status: ticketId, orderLineId, returnId,
        issueCategory, status, createdOn, lastModifiedOn (ISO, UTC). since: only tickets
        created from then (IST), as the portal's Claim Date Range filter.

        MAIN has 17,000+ tickets: 500 a page (the portal's 50 meant 340+ calls, and one call stuck
        for a minute on 23 Oct 2026 lost the whole list; 2,000 a page is refused). A page that
        times out or comes back as an error page is asked again, up to `tries` times."""
        out: list[dict] = []
        page = 0
        while True:
            params = [("fetchAccio", "true"), ("modelType", model), ("page", page), ("pageSize", page_size),
                      *(("status", s) for s in SPF_STATUSES)]
            if since:
                params += [("startDate", f"{since:%Y-%m-%d %H:%M:%S}"),
                           ("endDate", f"{datetime.now() + timedelta(days=1):%Y-%m-%d 23:59:59}")]
            from edots.core.retry import retry_call
            # timeouts and error pages come and go: waits 15, 30 s (edots.core.retry)
            data = retry_call(lambda: self._call("GET", f"{SPF_API}/v2/getTickets", params=params), tries=tries,
                              wait=lambda n: 15 * n, on=(Exception,), log=log, what=f"SPF tickets page {page}",
                              sleep=lambda s: time.sleep(s))
            from ..core.shapes import MyntraSpfSjitTicket, MyntraSpfTicket, check_rows
            shape = MyntraSpfSjitTicket if model == "SJIT" else MyntraSpfTicket
            rows = check_rows(data.get("data") or [], shape, f"Myntra {model} SPF ticket", key="ticketId")
            out += rows
            if last_page(rows, len(out), (data.get("status") or {}).get("totalCount"), page_size):
                return out
            page += 1

    def spf_claim(self, ticket_id) -> dict:
        """One claim as its portal page shows it: status, history (JSON text, status -> IST time),
        validationReason / rejectReasonDescription, compensationAmount, utr, paymentInitiatedOn,
        fwTicketId (the Seller Support ticket when the claim was taken up there)."""
        data = self._call("GET", f"{SPF_API}/v2/fetchClaimByTicketId",
                          params={"id": ticket_id, "fetchAccio": "true"}).get("data") or []
        if not data:
            return {}
        from ..core.shapes import MyntraSpfClaim, check_rows
        return check_rows(data[:1], MyntraSpfClaim, "Myntra SPF claim", key="ticketId")[0]

    def spf_comments(self, fw_ticket_id) -> list[dict]:
        """The Seller Support replies of a claim's fwTicketId: comment (HTML), user, createdOn
        (MM-DD-YYYY HH:MM:SS IST), newest first."""
        return self._call("GET", f"{SPF_API}/getComments", params={"fwTicketId": fw_ticket_id}).get("data") or []

    def spf_reply(self, claim: dict, comment: str) -> None:
        """Answer a claim waiting on us (AWAITING_SELLER_RESPONSE), as the portal's Edit screen does
        (QUIRY tools/myntra-spf-bulk-reply.js): PUT updateClaim with the whole claim sent back
        unchanged (proof links as lists, meta as an object), minus styleInfo / sellerId, plus
        status OPEN, replyComment and no attachments."""
        meta = claim.get("meta") or {}
        if isinstance(meta, str):
            try:
                meta = json.loads(meta)
            except ValueError:
                meta = {}
        meta = dict(meta)
        for key, src in (("returnTrackingId", "returnTrackingId"), ("tagLoopId", "tagLoopId"),
                         ("finalAmount", "finalAmount"), ("isOCRVerified", "ocrVerified")):
            if claim.get(src) is not None:
                meta[key] = claim[src]
        if claim.get("eligibleForTagLoop") is not None:
            meta["isEligibleForTagLoop"] = str(claim["eligibleForTagLoop"])

        def proofs(one, many):
            v = claim.get(many) if claim.get(many) is not None else claim.get(one)
            v = v if isinstance(v, list) else str(v or "").split(",")
            return [x.strip() for x in v if x and str(x).strip()]

        video = proofs("videoProofUrl", "videoProofUrls")
        body = {k: v for k, v in claim.items() if k not in ("styleInfo", "sellerId")}
        body.update({"lmdoLastModifiedOn": claim.get("returnDeliveredDate") or claim.get("lmdoLastModifiedOn"),
                     "meta": meta, "isOCRVerified": str(meta.get("isOCRVerified")).lower() == "true",
                     "status": "OPEN", "replyComment": comment[:300], "attachments": [],
                     "shippingLabelProofUrl": proofs("shippingLabelProofUrl", "shippingLabelProofUrls"),
                     "productProofUrl": proofs("productProofUrl", "productProofUrls"),
                     "videoProofUrl": video[0] if video else None})
        data = self._call("PUT", f"{SPF_API}/updateClaim", json=body)
        st = data.get("status") or {}
        if st and st.get("statusType") not in (None, "SUCCESS"):
            raise RuntimeError(f"Myntra refused the reply: {st.get('statusMessage')}")

    def spf_dispute(self, claim: dict, comment: str, reason: str = "Others") -> None:
        """Open a dispute on a rejected claim, as the portal's Open Dispute box does (captured
        4 Nov 2026): POST createFwTicket; the claim then turns AWAITING_AGENT_RESPONSE. The box's
        reasons include "Others" and "Claim shouldn't have rejected"."""
        body = {k: claim.get(k) for k in ("ticketId", "orderId", "returnId", "trackingId", "skuId", "styleId", "issueCategory")}
        body.update({"description": f"{claim.get('description') or ''},{comment}", "returnReason": reason, "attachments": []})
        st = self._call("POST", f"{SPF_API}/createFwTicket", json=body).get("status") or {}
        if st and st.get("statusType") not in (None, "SUCCESS"):
            raise RuntimeError(f"Myntra refused the dispute: {st.get('statusMessage')}")

    def spf_sjit_item(self, fact_core_id) -> dict:
        """One SJIT / FBM item as the new SJIT claim tool's search shows it ("Search Fact Core Items eligible
        for SPF", captured 25 Nov 2026): itemStatus (SHIPPED = out of Myntra's warehouse, STORED = back in
        stock), itemType, inwardDate, grnDate, roId / roStatus (return to vendor), ticketId / issueCategory /
        status of a claim already on it. Empty when the portal knows no such item."""
        data = self._call("GET", f"{SPF_API}/fetchNewClaimSJIT",
                          params={"factCoreId": fact_core_id, "fetchAccio": "true"}).get("data")
        return (data[0] if data else {}) if isinstance(data, list) else (data or {})

    def spf_bulk_claim(self, order_line_ids: list, category: str, description: str,
                       model: str = "PPMP", seller: int | None = None) -> int:
        """One bulk claim, as the portal's bulk upload does it: an xlsx with one column (PPMP: OrderId,
        order line ids; SJIT: FactCoreId, the items' core_item_id; max SPF_BULK_MAX) is put on the claims
        blob store, then createRnrBulkTickets is called with its link and the model. Returns the job id;
        the tickets turn up in spf_tickets(model) a minute or so later."""
        import io
        import xlsxwriter
        if not 0 < len(order_line_ids) <= SPF_BULK_MAX:
            raise ValueError(f"a bulk claim takes 1 to {SPF_BULK_MAX} order lines, not {len(order_line_ids)}")
        buf = io.BytesIO()
        wb = xlsxwriter.Workbook(buf, {"in_memory": True})
        ws = wb.add_worksheet()
        ws.write_string(0, 0, SPF_BULK_COLUMN[model])
        for row, oli in enumerate(order_line_ids, 1):
            ws.write_number(row, 0, int(oli)) if str(oli).isdigit() else ws.write_string(row, 0, str(oli))
        wb.close()
        seller = seller or self.partner_id() or 0
        name = f"{seller}_{int(time.time() * 1000)}"
        token = self._call("GET", f"{API.rsplit('/', 1)[0]}/file-manager/getUploadToken/spfJob",
                           params={"fileNames": name}).get(name) or {}
        if not token.get("sasUrl") or not token.get("fileNameWithPath"):
            raise RuntimeError("Myntra SPF upload token missing from the portal's answer")
        r = self.http.put(token["sasUrl"], data=buf.getvalue(), timeout=self.timeout,
                          headers={"x-ms-blob-type": "BlockBlob", "Content-Type": XLSX})
        if r.status_code not in (200, 201):
            raise RuntimeError(f"Myntra SPF claim file upload failed: HTTP {r.status_code}")
        data = self._call("POST", f"{SPF_API}/createRnrBulkTickets", json={
            "fileUrl": f"{SPF_BLOB}/{token['fileNameWithPath']}", "description": description,
            "issueCategory": category, "modelType": model})
        if not data.get("jobId"):
            raise RuntimeError(f"Myntra SPF bulk claim not accepted: {str(data)[:200]}")
        log.info("SPF bulk claim %s: %d order lines, job %s", category, len(order_line_ids), data["jobId"])
        return int(data["jobId"])


    # ------------------------------------------------------------ colour grouping (Catalog > My requests)
    GROUPING_BLOB = "https://myntracms.blob.core.windows.net/diy-assets/"

    def style_grouping_submit(self, name: str, xlsx: bytes, comments: str = "Catalog Hygiene") -> int:
        """One style-grouping upload, as the partner portal's Catalog > Style Grouping does it (owner's
        capture, 2 Nov 2026): the xlsx (Unique ID, Group Type, Style ID) is put on the CMS blob store
        with an upload token, then style-grouping/bulk-upload/submit is called with its link.
        Returns the job id (its progress: style_grouping_jobs)."""
        base = API.rsplit("/", 1)[0]
        token = self._call("GET", f"{base}/file-manager/getUploadToken/cms", params={"fileNames": name}).get(name) or {}
        if not token.get("sasUrl"):
            raise RuntimeError("Myntra grouping upload token missing from the portal's answer")
        r = self.http.put(token["sasUrl"], data=xlsx, timeout=self.timeout,
                          headers={"x-ms-blob-type": "BlockBlob", "Content-Type": XLSX})
        if r.status_code not in (200, 201):
            raise RuntimeError(f"Myntra grouping file upload failed: HTTP {r.status_code}")
        url = token["sasUrl"].split("?")[0]
        data = self._call("POST", f"{base}/diy-cataloguing/style-grouping/bulk-upload/submit", json={
            "urlEntry": {"fileName": unquote(url.rsplit("/", 1)[-1]).rsplit("/", 1)[-1], "url": url},
            "listingEntry": {"listingComments": comments, "listingStatus": "A"}})
        if not data.get("id"):
            raise RuntimeError(f"Myntra grouping upload not accepted: {str(data)[:200]}")
        log.info("Style grouping %s: job %s", name, data["id"])
        return int(data["id"])

    def style_grouping_jobs(self, size: int = 100, page: int = 1) -> list[dict]:
        """The style-grouping upload jobs, newest first: id, status (WAITING / COMPLETED /
        PARTIAL_COMPLETE / FAILED), totalRecords, processedRecords, erredRecords, createdAt."""
        base = API.rsplit("/", 1)[0]
        data = self._call("POST", f"{base}/diy-cataloguing/style-grouping/find/entries", safe=True,
                          json={"pageNo": page, "pageSize": size, "sortOrder": "desc", "sortBy": "id"})
        return data.get("data") or []

    def style_grouping_report(self, job_id: int) -> str:
        """Download link of a job's result report (a zip: every row, done or why not)."""
        base = API.rsplit("/", 1)[0]
        return self._call("POST", f"{base}/diy-cataloguing/style-grouping/export/report", safe=True,
                          json={"id": [int(job_id)]}).get("fileDownloadPath") or ""


def expiry_warning(session: Session, warn_days: int, now: datetime | None = None, life_days: int = 15) -> str:
    """A line for Telegram when the login runs out within warn_days, else ''. Without cookie
    expiry dates (a pasted Cookie header) the session is taken to last life_days from saving."""
    now = now or datetime.now()
    ends = session.expires()
    guessed = not ends and session.saved_at is not None
    if guessed:
        ends = session.saved_at + timedelta(days=life_days)
    if not ends:
        return ""
    left = ends - now
    if left > timedelta(days=warn_days):
        return ""
    days = max(0, left.days)
    when = "today" if days == 0 else f"in {days} day(s)"
    if guessed:
        return f"Myntra portal session saved {session.saved_at:%d %b}: may expire soon ({when}, about {life_days} days)"
    return f"Myntra portal session expires {ends:%d %b %H:%M} ({when})"
