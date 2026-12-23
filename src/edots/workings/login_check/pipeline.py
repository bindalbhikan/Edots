"""Login check (8 AM daily): does every portal login the workings use still work? Told on Telegram before the
day's runs need them, not after they fail (owner, 14 Dec 2026: the Myntra Ads report failed on 13 and 14 Dec
because its login had ended, and nobody knew until the work schedule showed red).

Checked, each read-only (one sign-in or one question per portal, nothing changed on any portal):
  * Myntra partner portal, every account of portals/myntra.py ACCOUNTS: the session saved on the worker still
    answers, is for the right seller, and does not run out within MYNTRA_SESSION_WARN_DAYS (default 3).
  * Myntra Ads: the saved ads login still opens (renewed and saved back, as every ads run does).
  * Myntra Seller API: the token OMSGuru holds for each account's Myntra channel has not run out.
  * OMSGuru, AJIO, AJIO SRM, Flipkart Seller Hub, ERP: the bot can sign in (workings/core/clients.py).
  * Slikk: its saved token; an ended one is only noted, the next sale run signs in again by SMS code by itself.

What each problem means and what to do comes from core/failures.py (the same table as the failure alerts).
Telegram gets one message only when something needs the owner (a login that ended or was refused, one that runs
out soon, a portal that could not be checked); when every login works, nothing is sent. The run never fails for a
login that ended: the message is its result (a failed run would be a second alert for the same thing).
"""
from __future__ import annotations

import argparse
import logging
from dataclasses import asdict, dataclass
from datetime import datetime
from typing import Callable

from edots.core import http

from ..core import clients, rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import env, num
from ..core.failures import CONNECT, explain

log = logging.getLogger("bindal.login_check")

OK, SOON, ENDED, UNSURE, INFO = "ok", "soon", "ended", "unsure", "info"
ICON = {ENDED: "❌", SOON: "⚠️", UNSURE: "❔", INFO: "ℹ️", OK: "✅"}


@dataclass
class Login:
    name: str                 # "Myntra DBCC", "AJIO" ...
    state: str                # OK / SOON / ENDED / UNSURE / INFO
    detail: str = ""          # what was seen
    todo: str = ""            # what the owner does (ENDED / SOON / UNSURE)


def judged(name: str, exc: BaseException) -> Login:
    """A failed check: a known cause (core/failures.py) the owner must fix = ENDED; a missing setting, a portal that
    did not answer or anything not known = UNSURE (named, so a check that could not run is never read as fine)."""
    login = _judged(name, exc)
    rust_shadow.rec().add("judged", {"name": name, "type": type(exc).__name__, "message": str(exc),
                                     "login": asdict(login)})
    return login


def _judged(name: str, exc: BaseException) -> Login:
    text = f"{type(exc).__name__}: {exc}"
    known = explain(text)
    if known and known.owner and not known.again and "setting the run needs" not in known.cause:
        return Login(name, ENDED, known.cause, known.todo)
    if known:
        return Login(name, UNSURE, known.cause, known.todo)
    return Login(name, UNSURE, f"could not be checked ({type(exc).__name__}: {str(exc)[:150]})",
                 "Look again later; if the day's runs of this portal fail too, its site may be down")


def myntra_accounts(now: datetime, only: set[str] | None = None) -> list[Login]:
    """Every account of ACCOUNTS, or the ones named in `only` ("myntra dbcc")."""
    from ..portals import myntra
    warn = num("MYNTRA_SESSION_WARN_DAYS", 3)
    out = []
    for account, partner in myntra.ACCOUNTS.items():
        if only and "myntra" not in only and f"myntra {account.lower()}" not in only:
            continue
        name = f"Myntra {account}"
        try:
            text = myntra.from_worker(env, account)
            if not text:
                raise myntra.SessionExpired(f"no {account} session saved")
            session = myntra.parse_session(text)
            portal = myntra.MyntraPortal(session)
            portal.check()
            got = portal.partner_id()
        except Exception as exc:  # noqa: BLE001 - every account is told, one failure does not hide the rest
            login = judged(name, exc)
            if login.state == ENDED and "<ACCOUNT>" in login.todo:
                login.todo = login.todo.replace("<ACCOUNT>", account).split(" (Telegram:")[0]
            out.append(login)
            continue
        if got is not None and got != partner:
            out.append(Login(name, ENDED, f"the saved login opens seller {got}, not {partner}",
                             CONNECT.format(login=name)))
            continue
        soon = myntra.expiry_warning(session, warn, now)
        if soon:
            out.append(Login(name, SOON, soon, "Before then: " + CONNECT.format(login=name)))
        else:
            out.append(Login(name, OK))
    return out


def myntra_ads() -> list[Login]:
    from ..portals import myntra_ads as ads
    ads.connect()
    return [Login("Myntra Ads", OK)]


def myntra_api_tokens() -> list[Login]:
    """OMSGuru renews these itself about monthly; only one that has run out is told (borrowed_token raises)."""
    from ..portals import myntra_api
    oms = clients.omsguru()
    out = []
    for account in myntra_api.channels():
        try:
            myntra_api.borrowed_token(account, oms)
            out.append(Login(f"Myntra API {account}", OK))
        except Exception as exc:  # noqa: BLE001
            out.append(judged(f"Myntra API {account}", exc))
    return out


def slikk() -> list[Login]:
    from ..portals import slikk as sk
    token = sk.saved_token().get("accessToken", "")
    ends = sk.expires(token) if token else None
    if ends and ends > datetime.now(sk.IST):
        return [Login("Slikk", OK)]
    return [Login("Slikk", INFO, "token ended; the next sale run signs in again by SMS code by itself")]


def _sign_in(name: str, make: Callable) -> Callable[[], list[Login]]:
    def check() -> list[Login]:
        make()
        return [Login(name, OK)]
    return check


def _erp():
    from ..portals.erp import Erp
    Erp.from_env().login()


CHECKS: list[tuple[str, Callable[..., list[Login]]]] = [
    ("Myntra", myntra_accounts),
    ("Myntra Ads", myntra_ads),
    ("OMSGuru", _sign_in("OMSGuru", clients.omsguru)),
    ("Myntra API", myntra_api_tokens),
    ("AJIO", _sign_in("AJIO", clients.ajio)),
    ("AJIO SRM", _sign_in("AJIO SRM", clients.srm)),
    ("Flipkart", _sign_in("Flipkart", clients.flipkart)),
    ("ERP", _sign_in("ERP", _erp)),
    ("Slikk", slikk),
]


def _wanted(only: set[str]) -> set[str]:
    """The checks that look at the logins named in `only`: a check's own name, "myntra dbcc" (one account of the
    partner portal) or "myntra api dbcc" (the Seller API is asked for every account together)."""
    from ..portals import myntra
    accounts = {f"myntra {a.lower()}" for a in myntra.ACCOUNTS}
    return {"myntra" if o in accounts else "myntra api" if o.startswith("myntra api ") else o for o in only}


def check_all(now: datetime, only: set[str] | None = None) -> list[Login]:
    out: list[Login] = []
    wanted = _wanted(only) if only else None
    for name, check in CHECKS:
        if wanted and name.lower() not in wanted:
            continue
        try:
            out += check(now, only) if check is myntra_accounts else check()
        except Exception as exc:  # noqa: BLE001 - one portal's failure is its line, the others are still checked
            log.warning("Login check %s: %s", name, exc)
            out.append(judged(name, exc))
    for login in out:
        log.info("Login %s: %s %s", login.name, login.state, login.detail)
    return out


def message(logins: list[Login], now: datetime) -> str:
    """'' when every login works; else the logins that need the owner, each with what to do, then the rest."""
    need = [x for x in logins if x.state in (ENDED, SOON, UNSURE)]
    if not need:
        return ""
    ended = sum(x.state == ENDED for x in need)
    soon = sum(x.state == SOON for x in need)
    head = ", ".join(p for p in [f"{ended} ended" if ended else "", f"{soon} run out soon" if soon else "",
                                 f"{len(need) - ended - soon} not checked" if len(need) - ended - soon else ""] if p)
    lines = [f"🔐 <b>Portal logins · {now:%d %b, %I:%M %p}</b>", f"<i>{head}</i>", ""]
    for x in sorted(need, key=lambda x: (ENDED, SOON, UNSURE).index(x.state)):
        lines.append(f"{ICON[x.state]} <b>{telegram.esc(x.name)}</b>: {telegram.esc(x.detail)}")
        if x.todo:
            lines.append(f"👉 {telegram.esc(x.todo)}")
        lines.append("")
    fine = [x.name for x in logins if x.state == OK]
    if fine:
        lines.append(f"✅ <i>Working: {telegram.esc(', '.join(fine))}</i>")
    for x in logins:
        if x.state == INFO:
            lines.append(f"ℹ️ <i>{telegram.esc(x.name)}: {telegram.esc(x.detail)}</i>")
    return "\n".join(lines).rstrip()


def send_portal_status(logins: list[Login], full: bool = True) -> bool:
    """Best effort: the results go to the dashboard's Connections page (worker/logins.js, PUT
    /api/edots/connectors/portal-status): each login as it is, with the seller's number it must be for, so a new
    sign-in is never saved for another account. full: every portal was looked at (a login not named is gone).
    Never fails the run: without the settings, or on any error, it only logs."""
    from ..portals import myntra
    sellers = {f"Myntra {account}": str(partner) for account, partner in myntra.ACCOUNTS.items()}
    url, token = env("DASHBOARD_URL"), env("DASHBOARD_TOKEN")
    if not url or not token:
        log.info("Dashboard not configured (DASHBOARD_URL / DASHBOARD_TOKEN) - connector status not sent")
        return False
    try:
        r = http.request("PUT", f"{url.rstrip('/')}/api/edots/connectors/portal-status", timeout=30,
                         json={"full": full, "logins": [{**asdict(x), "seller": sellers.get(x.name, "")} for x in logins]},
                         headers={"Authorization": f"Bearer {token}"})
        if not http.ok(r):
            log.warning("Connector status not sent: HTTP %s", r.status_code)
            return False
        return True
    except Exception as exc:  # noqa: BLE001 - the login check's own result never depends on this
        log.warning("Connector status not sent: %s", type(exc).__name__)
        return False


def run(args) -> int:
    now = datetime.now()
    only = {p.strip().lower() for p in args.only.split(",") if p.strip()} if args.only else None
    rec = rust_shadow.start("login-check")
    logins = check_all(now, only)
    send_portal_status(logins, full=not only)
    text = message(logins, now)
    rec.put("now", now)
    rec.put("logins", [asdict(x) for x in logins])
    rec.put("text", text)
    rec.save()
    if not text:
        log.info("All %d logins work: nothing sent", len(logins))
        return 0
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py login-check", description="Check every portal login the workings use")
    p.add_argument("--only", default="", help="comma-separated logins to check, e.g. 'myntra dbcc,myntra ads' (default all)")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    return run_bot("Login check", p, run, argv, key="login_check")
