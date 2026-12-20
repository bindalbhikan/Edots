"""Slikk brand dashboard (brand.slikk.club): the seller's sales, for the daily sale report's SLIKK block.

Login is a mobile number + an SMS one-time code (no password):
  POST gateway.api.slikkclub.com/v1/auth/dashboard/login   {mobile, deviceId, otpType: "sms"}  -> SMS sent
  POST gateway.api.slikkclub.com/v1/auth/verify-otp        {mobile, deviceId, otp}  -> accessToken (15 days)
The SMS ("USE OTP: nnnnnn to log into your Slikk account ...", sender *-SLKCLB-T) reaches the owner's phone, whose
eDots app (SMS only) puts every SMS on the SMS tab of the Phone OTP sheet (SMS_SHEET_ID); the code is read from there.
The token is kept on the Telegram worker (KV, /api/portal-token?portal=slikk), so a code is asked only when it ends.

Sales: GET dashboard-api.slikkclub.com/merchant/sales?from=YYYY-MM-DD&to=YYYY-MM-DD(exclusive)&company_id=N
  sku_wise_sales_data {sku_invoice: {sku, order_date, total_quantity, total_amount, payment_status, ...}}
The window filter is not the order date (a line of order date D can show in the D+1 window), so a day is counted
by order_date from a window one day wider on each side. Only completed sales are listed (no cancel / return field).
"""
from __future__ import annotations

import base64
import json
import logging
import re
import time
import uuid
from collections import Counter
from datetime import date, datetime, timedelta, timezone

from ultron.core import http
from ultron.core.retry import backoff, retry_call

from ..core.config import env, num
from ..core.shapes import SlikkSale, check_rows

log = logging.getLogger("bindal.slikk")

GATEWAY = "https://gateway.api.slikkclub.com/v1/auth"
API = "https://dashboard-api.slikkclub.com"
IST = timezone(timedelta(hours=5, minutes=30), "IST")   # no daylight saving
OTP_SMS = re.compile(r"OTP:?\s*(\d{4,8}).*slikk", re.I | re.S)


class SlikkError(RuntimeError):
    pass


class LoggedOut(SlikkError):
    pass


# ------------------------------------------------------------------ token kept on the worker

def _worker(path: str, **kw):
    url, token = env("DASHBOARD_URL"), env("DASHBOARD_TOKEN")
    if not url or not token:
        return None
    try:
        return http.post(f"{url.rstrip('/')}{path}", params={"portal": "slikk"}, timeout=30,
                         headers={"Authorization": f"Bearer {token}", **kw.pop("headers", {})}, **kw)
    except http.FAILED as exc:
        log.warning("Slikk token: worker not reached (%s)", exc)
        return None


def saved_token() -> dict:
    r = _worker("/api/portal-token/read")
    if r is None or r.status_code != 200:
        return {}
    try:
        return json.loads(r.text)
    except ValueError:
        return {}


def save_token(data: dict) -> None:
    r = _worker("/api/portal-token", content=json.dumps(data), headers={"Content-Type": "application/json"})
    if r is None or not http.ok(r):
        log.warning("Slikk token not saved on the worker (next run asks for a new code)")


def expires(token: str) -> datetime | None:
    """The access token's end (the JWT's exp; not verified, only read)."""
    try:
        part = token.split(".")[1]
        claims = json.loads(base64.urlsafe_b64decode(part + "=" * (-len(part) % 4)))
        return datetime.fromtimestamp(int(claims["exp"]), IST)
    except (IndexError, KeyError, ValueError, TypeError):
        return None


# ------------------------------------------------------------------ login with the SMS code

def _sms_time(text: str) -> datetime | None:
    for fmt in ("%m/%d/%Y %H:%M:%S", "%d/%m/%Y %H:%M:%S", "%Y-%m-%d %H:%M:%S"):
        try:
            return datetime.strptime(text.strip(), fmt).replace(tzinfo=IST)
        except ValueError:
            continue
    return None


def otp_in(rows: list[list[str]], since: datetime) -> str | None:
    """The newest Slikk login code on the SMS tab received at `since` or later (rows: Received At, From, Message)."""
    found = None
    for row in rows:
        if len(row) < 3:
            continue
        at = _sms_time(row[0])
        m = OTP_SMS.search(row[2])
        if at and m and at >= since and ("SLKCLB" in row[1].upper() or "slikk" in row[2].lower()):
            if not found or at >= found[0]:
                found = (at, m.group(1))
    return found[1] if found else None


def sms_rows(last: int = 60) -> list[list[str]]:
    import gspread

    from ..core.gauth import credentials
    ws = gspread.authorize(credentials(["https://www.googleapis.com/auth/spreadsheets"])).open_by_key(
        env("SMS_SHEET_ID")).worksheet("SMS")
    return ws.get_all_values()[-last:]


def wait_for_otp(since: datetime, wait_seconds: float, poll_seconds: float = 10) -> str:
    end = time.monotonic() + wait_seconds
    while True:
        code = otp_in(sms_rows(), since)
        if code:
            return code
        if time.monotonic() >= end:
            raise SlikkError(f"no Slikk OTP SMS on the Phone OTP sheet within {int(wait_seconds)} s "
                             "(phone off, SMS only not on, or the SMS did not come)")
        time.sleep(poll_seconds)


def login(mobile: str, wait_seconds: float) -> dict:
    """A new token: the code is sent by SMS and read from the Phone OTP sheet. One code per call, never resent."""
    if not env("SMS_SHEET_ID"):
        raise SlikkError("SMS_SHEET_ID not set: the OTP cannot be read")
    device = str(uuid.uuid4())
    since = datetime.now(IST) - timedelta(seconds=60)   # the sheet's clock is the phone's: allow a small skew
    r = http.post(f"{GATEWAY}/dashboard/login", json={"mobile": mobile, "deviceId": device, "otpType": "sms"})
    body = http.json_of(r) if r.content else {}
    if not http.ok(r) or not body.get("success"):
        raise SlikkError(f"OTP not sent (HTTP {r.status_code} {str(body.get('message', ''))[:60]})")
    log.info("Slikk OTP sent; waiting for it on the Phone OTP sheet")
    otp = wait_for_otp(since, wait_seconds)
    r = http.post(f"{GATEWAY}/verify-otp", json={"mobile": mobile, "deviceId": device, "otp": otp})
    body = http.json_of(r) if r.content else {}
    data = body.get("data") or {}
    if not http.ok(r) or not data.get("accessToken"):
        raise SlikkError(f"OTP not accepted (HTTP {r.status_code} {str(body.get('message', ''))[:60]})")
    saved = {"accessToken": data["accessToken"], "refreshToken": data.get("refreshToken", ""), "deviceId": device,
             "savedAt": datetime.now(IST).isoformat(timespec="seconds")}
    save_token(saved)
    log.info("Slikk logged in; token saved until %s", expires(saved["accessToken"]))
    return saved


# ------------------------------------------------------------------ the dashboard API

class Slikk:
    def __init__(self, token: str):
        self.headers = {"Authorization": f"Bearer {token}", "Accept": "application/json"}
        self._company: int | None = None

    def _get(self, path: str, params: dict | None = None) -> dict:
        def once():
            r = http.get(f"{API}{path}", params=params, headers=self.headers, timeout=90)
            if r.status_code in (401, 403):
                raise LoggedOut(f"Slikk token refused (HTTP {r.status_code})")
            r.raise_for_status()
            return http.json_of(r)
        return retry_call(once, tries=3, wait=backoff(5, 30), on=http.PASSING + (http.HTTPError,), log=log,
                          what=f"Slikk {path}")

    def company_id(self) -> int:
        if self._company is None:
            if env("SLIKK_COMPANY_ID"):
                self._company = int(env("SLIKK_COMPANY_ID"))
            else:
                companies = (self._get("/dashboard/user/profile").get("data") or {}).get("company") or []
                if len(companies) != 1:
                    raise SlikkError(f"Slikk profile has {len(companies)} companies: set SLIKK_COMPANY_ID")
                self._company = int(companies[0]["id"])
        return self._company

    def sales(self, start: date, end: date) -> list[dict]:
        """The sale lines of the window start .. end (end not included)."""
        body = self._get("/merchant/sales", {"from": f"{start}", "to": f"{end}", "company_id": self.company_id()})
        if body.get("status") != "success" or not isinstance(body.get("sku_wise_sales_data"), dict):
            raise SlikkError(f"Slikk sales answer not understood ({str(body)[:80]})")
        rows = list(body["sku_wise_sales_data"].values())
        return check_rows(rows, SlikkSale, "Slikk sale line", key="sku")


def client() -> Slikk:
    """A Slikk client with a working token: the saved one, else a new login by SMS code (SLIKK_MOBILE)."""
    saved = saved_token()
    token = saved.get("accessToken", "")
    end = expires(token) if token else None
    if token and end and end > datetime.now(IST) + timedelta(hours=1):
        s = Slikk(token)
        try:
            s.company_id()
            return s
        except LoggedOut:
            log.info("Saved Slikk token refused: new login")
    mobile = env("SLIKK_MOBILE")
    if not mobile:
        raise SlikkError("no Slikk login: SLIKK_MOBILE not set")
    return Slikk(login(mobile, num("SLIKK_OTP_WAIT_SECONDS", 180))["accessToken"])


def units_by_day(days: list[date], s: Slikk | None = None) -> Counter:
    """Counter{day: units} by order date for the report days (a day without sale = 0: the API covers it)."""
    s = s or client()
    end = min(days[-1] + timedelta(days=2), date.today() + timedelta(days=1))
    wanted = set(days)
    units: Counter = Counter({d: 0 for d in days})
    for row in s.sales(days[0] - timedelta(days=1), end):
        d = date.fromisoformat(str(row["order_date"])[:10])
        if d in wanted:
            units[d] += int(round(float(row["total_quantity"])))
    return units
