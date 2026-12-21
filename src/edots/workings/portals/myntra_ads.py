"""Myntra Ads ("Mint Advantage", advertising.myntra.com): PLA spend, revenue and ROI, read only.

The ads login is the owner's own sign-in (Myntra refuses a bot's sign-in; it is never worked around): the owner signs
in once in Chrome and copies the Cookie header of a spectrum-advertising-api.myntra.com call from DevTools, and
scripts/myntra/myntra_session.py ADS saves it on the Telegram worker (KV, /api/portal-token?portal=myntra_ads). Each
run renews the cookies through the boot call and saves them back quietly; the login lasts 30 days from its last use.
A run never signs out. HTTP 403 "Forbidden:Unauthorized" = the login ended: SessionExpired asks for a new one.

Calls and fields: docs/knowledge/myntra-ads.md. Dates are epoch milliseconds of IST days. The ad accounts the login may
open come from the boot call (user.teams: ad account AA... + business account BA...), never from the code.
"""
from __future__ import annotations

import json
import logging
import re
from dataclasses import dataclass
from datetime import date, datetime, timedelta, timezone

from edots.core import http
from edots.core.retry import backoff, retry_call

from ..core.config import env

log = logging.getLogger("bindal.myntra_ads")

API = "https://spectrum-advertising-api.myntra.com/api"
SITE = "https://advertising.myntra.com"
KEEP = ("erp.at", "erp.rt", "session", "_xsrf")      # the ads login; the rest of a pasted header is Myntra's other sites
IST = timezone(timedelta(hours=5, minutes=30))
PAGE = 50
UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) "
      "Chrome/131.0.0.0 Safari/537.36")
VIEW_CAMPAIGN = "REPORT_VIEW_CAMPAIGN_VIEW_UNSPECIFIED"
VIEW_DAILY = "REPORT_VIEW_DAILY_VIEW"
VIEW_PLACEMENT = "REPORT_VIEW_PLACEMENT_VIEW"
VIEW_ADGROUP = "REPORT_VIEW_ADGROUP_VIEW"
VIEW_STYLE = "REPORT_VIEW_STYLE_VIEW"


class SessionExpired(RuntimeError):
    """No ads login saved, or Myntra no longer accepts it: the owner signs in again."""


@dataclass(frozen=True)
class AdAccount:
    ad_account: str
    business: str
    name: str = ""
    brands: tuple[str, ...] = ()


def parse_cookies(text: str) -> dict[str, str]:
    """The ads cookies from what the owner pasted: {"cookie": "..."} JSON, a DevTools Cookie header (a line "cookie"
    with the value on the next line, or "cookie: ..."), a "Copy as cURL" or the bare header."""
    text = (text or "").strip()
    try:
        data = json.loads(text)
        if isinstance(data, dict) and isinstance(data.get("cookie"), str):
            text = data["cookie"]
    except ValueError:
        m = (re.search(r"(?:-b|--cookie)\s+(['\"])(.*?)\1", text, re.S)
             or re.search(r"(?im)^cookie[ \t]*\r?\n[ \t]*([^\r\n]+)", text)
             or re.search(r"(?im)^[ \t]*cookie:\s*([^'\"\r\n]+)", text))
        if m:
            text = m.group(m.lastindex)
    out: dict[str, str] = {}
    for part in text.split(";"):
        name, sep, value = part.strip().partition("=")
        if sep and name in KEEP:
            out[name] = value       # a name twice: the later one (the browser sends the newest last)
    return out


def ms(day: date, end: bool = False) -> int:
    """The IST day's first (or last) millisecond."""
    start = int(datetime(day.year, day.month, day.day, tzinfo=IST).timestamp() * 1000)
    return start + 86_400_000 - 1 if end else start


def day_of(value) -> date:
    return datetime.fromtimestamp(int(value) / 1000, IST).date()


def num(value) -> float:
    """A metric as a number: the API sends some as text ("91027"), some as numbers, units / revenue / roi of a
    campaign, ad group or style as {direct, indirect, total} (the total is taken); empty = 0."""
    if isinstance(value, dict):
        value = value.get("total")
    if value in (None, ""):
        return 0.0
    return float(value)


# ------------------------------------------------------------------ the login kept on the worker

def _worker(path: str, **kw):
    url, token = env("DASHBOARD_URL"), env("DASHBOARD_TOKEN")
    if not url or not token:
        return None
    try:
        return http.post(f"{url.rstrip('/')}{path}", params={"portal": "myntra_ads"}, timeout=30,
                         headers={"Authorization": f"Bearer {token}", **kw.pop("headers", {})}, **kw)
    except http.FAILED as exc:
        log.warning("Myntra Ads login: worker not reached (%s)", exc)
        return None


def saved_session() -> str:
    """The login saved on the worker, else MYNTRA_ADS_SESSION_JSON (a local run)."""
    r = _worker("/api/portal-token/read")
    if r is not None and r.status_code == 200:
        return r.text
    return env("MYNTRA_ADS_SESSION_JSON") or ""


def save_session(cookies: dict[str, str], source: str = "bot") -> bool:
    body = {"savedAt": datetime.now(IST).isoformat(timespec="seconds"), "source": source,
            "cookie": "; ".join(f"{k}={v}" for k, v in cookies.items())}
    r = _worker("/api/portal-token", content=json.dumps(body), headers={"Content-Type": "application/json"})
    if r is None or not http.ok(r):
        log.warning("Myntra Ads login not saved on the worker (HTTP %s)", getattr(r, "status_code", "-"))
        return False
    return True


# ------------------------------------------------------------------ the API

class MyntraAds:
    def __init__(self, cookies: dict[str, str], timeout: float = 60):
        if not cookies.get("erp.at") and not cookies.get("session"):
            raise SessionExpired("no Myntra Ads login saved (python scripts/myntra/myntra_session.py ADS)")
        self.http = http.client(timeout=timeout, headers={
            "x-myntra-app-name": "mintadvantage", "X-Requested-With": "XMLHttpRequest", "Accept": "application/json",
            "Origin": SITE, "Referer": SITE + "/", "User-Agent": UA})
        for name, value in cookies.items():
            self.http.cookies.set(name, value, domain="spectrum-advertising-api.myntra.com")
        self.start = dict(cookies)
        self.user: dict = {}
        self.accounts: list[AdAccount] = []

    def cookies(self) -> dict[str, str]:
        """The login as it is now: the boot call renews erp.at / erp.rt / session."""
        out = dict(self.start)
        for c in self.http.cookies.jar:
            if c.name in KEEP:
                out[c.name] = c.value
        return out

    def _call(self, method: str, path: str, account: AdAccount | None = None, **kw) -> dict:
        headers = kw.pop("headers", {})
        if account:
            headers = {"ad-account-id": account.ad_account, "business-account-id": account.business, **headers}

        def once():
            return self.http.request(method, API + path, headers=headers, **kw)
        r = retry_call(once, tries=3, wait=backoff(5, 30), on=http.PASSING, log=log, what=f"Myntra Ads {path}")
        if r.status_code in (401, 403):
            raise SessionExpired(f"Myntra Ads login ended (HTTP {r.status_code} on {path}): sign in again and run "
                                 "python scripts/myntra/myntra_session.py ADS")
        if r.status_code >= 500:   # one more try after a pause: the reporting service answers 5xx at times
            r = retry_call(once, tries=2, wait=backoff(20, 20), on=http.PASSING, log=log, what=f"Myntra Ads {path}")
        r.raise_for_status()
        data = http.json_of(r)
        status = (data.get("status") or {}) if isinstance(data, dict) else {}
        if str(status.get("statusType", "SUCCESS")).upper() not in ("SUCCESS", ""):
            raise RuntimeError(f"Myntra Ads {path}: {status.get('statusMessage') or status}")
        return data

    def boot(self) -> list[AdAccount]:
        """Renews the login and lists the ad accounts the login may open (user.teams)."""
        data = self._call("GET", "/boot/mintadvantage", headers={"x-myntra-knuth": "yes"})
        self.user = data.get("user") or {}
        if not self.user:
            raise SessionExpired("Myntra Ads boot call has no user: the login ended, sign in again")
        found: list[AdAccount] = []
        for team in self.user.get("teams") or []:
            ids = {str(v.get("value"))[:2]: str(v.get("value")) for v in team.get("values") or []
                   if isinstance(v, dict) and v.get("value")}
            acc = AdAccount(ids.get("AA", ""), ids.get("BA", ""))
            if acc.ad_account and acc.business and acc not in found:
                found.append(acc)
        return found

    def details(self, acc: AdAccount) -> AdAccount:
        d = self._call("GET", "/mint/accounts/ad-account/details", acc,
                       params={"adAccountId": acc.ad_account, "enrichPartnerDetails": "false"}).get("data") or {}
        return AdAccount(acc.ad_account, acc.business, str(d.get("accountName") or "").strip(),
                         tuple(d.get("brandCodes") or ()))

    def summary(self, acc: AdAccount, start: date, end: date) -> dict:
        """{overall_summary, detailed_summary[] (date ms, reporting_metrics), last_updated_*}."""
        return self._call("POST", "/mint/reporting/getSummary", acc, json={
            "ad_account_id": acc.ad_account, "date_filter": {"start_date": ms(start), "end_date": ms(end, True)}}
        ).get("data") or {}

    def report(self, acc: AdAccount, view: str, start: date, end: date, **filters) -> list[dict]:
        """Every row of a report view, page by page (campaign_id / ad_group_id narrow the ad group and style views)."""
        rows: list[dict] = []
        page = 1
        while True:
            body = {"ad_account_id": acc.ad_account, "pagination_context": {"page_number": page, "page_size": PAGE},
                    "date_filter": {"start_date": ms(start), "end_date": ms(end, True)}, "report_view": view,
                    "sorting": [], **filters}
            data = self._call("POST", "/mint/reporting/getReport", acc, json=body).get("data") or {}
            level = data.get(data.get("report_data") or "") or {}
            got = next((v for v in level.values() if isinstance(v, list) and v), [])
            rows += got
            total = int(data.get("total_records") or 0)
            if not got or len(rows) >= total:
                return rows
            page += 1

    def wallet(self, acc: AdAccount) -> dict:
        return self._call("GET", "/mint/getWalletSummary", acc, params={"ad_account_id": acc.ad_account}).get("data") or {}

    def action_cards(self, acc: AdAccount) -> list[dict]:
        data = self._call("POST", "/mint/khabri/getActionCards", acc, json={
            "ad_account_id": acc.ad_account, "pagination": {"page": 0, "size": 20}, "filter": {"insightIds": []}})
        return (data.get("data") or {}).get("cards") or []


def connect() -> MyntraAds:
    """The ads API on the saved login, renewed and saved back; SessionExpired when there is none or it ended."""
    cookies = parse_cookies(saved_session())
    ads = MyntraAds(cookies)
    ads.accounts = ads.boot()
    now = ads.cookies()
    if now != cookies:
        save_session(now)
    return ads
