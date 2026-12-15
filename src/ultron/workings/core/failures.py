"""Known failure causes: what an error means and what the owner does about it, in one place.

A failed run used to reach Telegram as the raw error only ("SessionExpired: portal answered HTTP 401: logged
out"), and the watcher's plain alert (when its model is down) had no next step either. explain() turns an
error text into a cause and the one thing to do, for the failures seen in practice: a portal login that ended,
a login the portal refused, a login missing from the secrets, a run stopped at its time limit.

Used by the bot frame (core/app.py: the failure message), the morning login check (workings/login_check) and
the run watcher (agent.toml [watch] hints: the model's task and the plain alert). Each cause says whether
running again is enough (`again`): a logout in the middle of a run of a portal the bot signs in to by itself
(OMSGuru, AJIO) is, a Myntra login that ended is not (only the owner can sign in: reCAPTCHA). The automatic
rerun itself stays with the watcher's safe list ([watch] retry / retry_when in agent.toml), which never holds a
run that raises tickets or changes stock.
"""
from __future__ import annotations

import re
from dataclasses import dataclass


@dataclass(frozen=True)
class Cause:
    portal: str          # the system it is about ("" = none in particular)
    cause: str           # what happened, in everyday words
    todo: str            # the one next step for the owner
    owner: bool = True   # True = it stays broken until the owner acts
    again: bool = False  # True = running the work again is enough (the next run signs in anew)


MYNTRA_LOGIN = ("Sign in to that Myntra partner account in Chrome, then run "
                "python scripts/myntra/myntra_session.py {account} on the PC")

# (pattern, cause); the first pattern that matches wins, so the specific ones come first
KNOWN: list[tuple[re.Pattern, Cause]] = [(re.compile(p, re.I), c) for p, c in [
    (r"Myntra Ads (login ended|boot call has no user)|no Myntra Ads login saved",
     Cause("Myntra Ads", "The Myntra Ads login has ended",
           "Sign in at advertising.myntra.com in Chrome, copy the Cookie header of an API call, then run "
           "python scripts/myntra/myntra_session.py ADS on the PC")),
    (r"OMSGuru's Myntra API token for (\w+) expired|OMSGuru channel \S+ \((\w+)\) holds no Myntra API token",
     Cause("Myntra Seller API", "OMSGuru's Myntra API token for {account} has run out",
           "Reconnect the {account} Myntra channel in OMSGuru (its channel settings), so OMSGuru gets a new token")),
    (r"no (MAIN|DBCC|FMCC|EXIM|PPMP) session saved",
     Cause("Myntra {account}", "No Myntra login is saved for {account}", MYNTRA_LOGIN)),
    (r"no Myntra session saved|Myntra session JSON not understood|SessionExpired: portal|"
     r"portal answered HTTP \d+[^\n]*logged out",
     Cause("Myntra", "A Myntra partner portal login has ended",
           MYNTRA_LOGIN.replace("{account}", "<ACCOUNT>") + " (Telegram: Myntra > Login check says which account)")),
    (r"Session expired / not logged in|Got the login page instead of the order page",
     Cause("OMSGuru", "OMSGuru logged the bot out during the run",
           "Run it again (report runs are started again once by the watcher by themselves)",
           owner=False, again=True)),
    (r"OMSGuru login failed",
     Cause("OMSGuru", "OMSGuru refused the bot's login",
           "Check that OMSGURU_EMAIL / OMSGURU_PASSWORD / OMSGURU_OTP (GitHub secrets and .env) still work on the site")),
    (r"AJIO login rejected",
     Cause("AJIO", "AJIO refused the bot's login",
           "Check that AJIO_USERNAME / AJIO_PASSWORD (GitHub secrets and .env) still work on seller.ajio.com")),
    (r"AJIO login (did not create a session|callback answered HTTP 5\d\d|page not found)",
     Cause("AJIO", "AJIO's sign-in page failed for a moment",
           "Run it again (report runs are started again once by the watcher by themselves)",
           owner=False, again=True)),
    (r"Flipkart login failed: HTTP 5\d\d",
     Cause("Flipkart", "Flipkart's sign-in page failed for a moment",
           "Run it again (report runs are started again once by the watcher by themselves)",
           owner=False, again=True)),
    (r"Flipkart login failed",
     Cause("Flipkart", "Flipkart refused the bot's login",
           "Check that FLIPKART_EMAIL / FLIPKART_PASSWORD (GitHub secrets and .env) still work on Seller Hub")),
    (r"SRM login failed",
     Cause("AJIO SRM", "SRM refused the bot's login",
           "Check that SRM_USERNAME / SRM_PASSWORD (GitHub secrets and .env) still work on the SRM site")),
    (r"ERP login now asks for an OTP",
     Cause("ERP", "The ERP login now asks for an OTP, which the bot cannot answer",
           "Turn off the OTP for the bot's ERP user, or give the bot a user without one")),
    (r"ERP login failed",
     Cause("ERP", "The ERP refused the bot's login",
           "Check that ERP_USERNAME / ERP_PASSWORD / ERP_USER_TOKEN (GitHub secrets and .env) still work")),
    (r"Slikk token refused|no Slikk login",
     Cause("Slikk", "The Slikk login has ended and no new one could be made",
           "Check that SLIKK_MOBILE is set and the ULTRON app's SMS only mode is on, so the code reaches the sheet")),
    (r"(?-i:\b([A-Z][A-Z0-9_]+_[A-Z0-9_]+(?: / [A-Z][A-Z0-9_]+)*) not set\b)",
     Cause("", "A setting the run needs is missing: {account}",
           "Add {account} as a GitHub secret (and to .env on the PC)")),
    (r"stopped after RUN_TIMEOUT|The job (running on runner .* )?has exceeded the maximum execution time",
     Cause("", "The run took longer than its time limit and was stopped",
           "Look at what slowed it (the run's log); if the work simply grew, raise the workflow's time limit")),
]]


def explain(text: str) -> Cause | None:
    """The known cause of an error text (an exception, a log), with {account} filled in; None = not known."""
    for pattern, c in KNOWN:
        m = pattern.search(text or "")
        if not m:
            continue
        account = next((g for g in m.groups() if g), "") if m.groups() else ""
        return Cause(c.portal.replace("{account}", account), c.cause.replace("{account}", account),
                     c.todo.replace("{account}", account), c.owner, c.again)
    return None


def hint(text: str) -> str:
    """One line for the run watcher's model and plain alert (agent.toml [watch] hints); '' = no known cause."""
    c = explain(text)
    if not c:
        return ""
    return f"Known cause: {c.cause}. What to do: {c.todo}." + (
        " Running it again is enough." if c.again else "")
