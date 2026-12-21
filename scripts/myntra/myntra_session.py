#!/usr/bin/env python
"""Save a Myntra login for the bots: the partner portal per seller account, and the Myntra Ads login (ADS). One
script for both (owner, 11 Dec 2026; myntra_ads_session.py merged in here).

    python scripts/myntra/myntra_session.py                  every login with a file in scripts/myntra/:
                                                      main.txt (MAIN 19170), dbcc.txt (DBCC 32207),
                                                      fmcc.txt (FMCC 35426), exim.txt (EXIM 109704), ads.txt (ADS)
    python scripts/myntra/myntra_session.py ACCOUNT          that account (or ADS): its .txt file, else the clipboard
    python scripts/myntra/myntra_session.py ACCOUNT FILE     that account (or ADS) from FILE

Myntra Ads (ADS; Myntra refuses a bot's own sign-in, so the owner signs in once): sign in on
https://advertising.myntra.com, F12 > Network > reload > any spectrum-advertising-api.myntra.com request > Headers,
copy the request headers (or the "cookie" value) into scripts/myntra/ads.txt or the clipboard. Only the ads cookies
are kept; they are checked against the ads API (the boot call must list ad accounts), then saved on the Telegram
worker (KV myntra_ads_session) and in myntra_session_ads.json here (git-ignored). Each myntra-ads run renews them.

How to get the login, once per account:
  1. In Chrome, log in on https://partners.myntrainfo.com with that account.
  2. F12 > Network > reload the page > click any partnersapi.myntrainfo.com request > Headers.
  3. Copy the request headers (or just the "cookie" value) into scripts/myntra/<account>.txt.
  4. Run the command, then delete the .txt files (they hold live logins).

The login cookies (erp.at, erp.rt, session) are httpOnly: browser JavaScript and page-level
network captures (netcap) never contain them, only DevTools shows them.

The cookies are checked against the portal (logged in, and really that account), then saved to
the Telegram worker (the copy the bots read; DASHBOARD_URL / DASHBOARD_TOKEN from .env) and to
myntra_session_<account>.json here (git-ignored). MAIN also goes to the GitHub secret
MYNTRA_SESSION_JSON. --no-push only writes the local file. After that the bot keeps every
saved session alive by using it twice a day and saving the cookies the portal renews.
"""
import json
import os
import subprocess
import sys
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "src"))

from edots.workings.portals.myntra import SELLERS as ACCOUNTS, MyntraPortal, SessionExpired, parse_session  # noqa: E402

REPO = "bindalbhikan/Ultron"
ADS = "ADS"   # the Myntra Ads login (advertising.myntra.com), not a seller account
LOGINS = [*ACCOUNTS, ADS]
DROP = ROOT / "scripts" / "myntra"  # main.txt, dbcc.txt, fmcc.txt, exim.txt, ads.txt: request headers copied from DevTools


def clipboard() -> str:
    try:
        r = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-Clipboard -Raw"],
                           capture_output=True, text=True, timeout=20)
        return r.stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""


def push(text: str, account: str) -> bool:
    from dotenv import dotenv_values

    from edots.core import http
    cfg = {**dotenv_values(ROOT / ".env"), **os.environ}
    url, token = (cfg.get("DASHBOARD_URL") or "").rstrip("/"), cfg.get("DASHBOARD_TOKEN") or ""
    if not url or not token:
        print("Worker NOT updated: DASHBOARD_URL / DASHBOARD_TOKEN missing in .env")
        return False
    w = http.post(f"{url}/api/myntra-session", content=text, timeout=30, params={"account": account.lower()},
                  headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
    print(f"Worker session {account} updated" if http.ok(w) else f"Worker NOT updated: HTTP {w.status_code} {w.text[:100]}")
    if not http.ok(w):
        return False
    if account == "MAIN":   # fallback copy for the sale run
        try:
            r = subprocess.run(["gh", "secret", "set", "MYNTRA_SESSION_JSON", "--repo", REPO],
                               input=text, text=True, capture_output=True, cwd=ROOT)
            ok, why = not r.returncode, (r.stderr or r.stdout).strip()
        except OSError:     # no GitHub CLI here: the REST API with git's saved GitHub login
            ok, why = secret_by_api("MYNTRA_SESSION_JSON", text)
        print(f"GitHub secret MYNTRA_SESSION_JSON updated on {REPO}" if ok else f"GitHub secret NOT updated: {why}")
    return True


def secret_by_api(name: str, value: str) -> tuple[bool, str]:
    """Set a repo secret without the GitHub CLI: token from `git credential fill`, value sealed
    with the repo's public key (PyNaCl)."""
    import base64

    from edots.core import http
    try:
        from nacl import encoding, public
    except ImportError:
        return False, "install PyNaCl (python -m pip install pynacl) or the GitHub CLI"
    r = subprocess.run(["git", "credential", "fill"], input="protocol=https\nhost=github.com\n\n",
                       text=True, capture_output=True, cwd=ROOT, timeout=30)
    token = next((l.split("=", 1)[1] for l in r.stdout.splitlines() if l.startswith("password=")), "")
    if not token:
        return False, "no saved GitHub login in git"
    api = f"https://api.github.com/repos/{REPO}/actions/secrets"
    head = {"Authorization": f"Bearer {token}", "Accept": "application/vnd.github+json"}
    k = http.get(f"{api}/public-key", headers=head, timeout=30)
    if not http.ok(k):
        return False, f"public key: HTTP {k.status_code}"
    key = http.json_of(k)
    box = public.SealedBox(public.PublicKey(key["key"].encode(), encoding.Base64Encoder()))
    sealed = base64.b64encode(box.encrypt(value.encode())).decode()
    p = http.request("PUT", f"{api}/{name}", headers=head, timeout=30,
                     json={"encrypted_value": sealed, "key_id": key["key_id"]})
    return http.ok(p), f"HTTP {p.status_code}"


def save_ads(text: str, where: str, push_it: bool) -> bool:
    """Check the Myntra Ads cookies against the ads API and save them; True when saved."""
    from dotenv import dotenv_values
    for k, v in dotenv_values(ROOT / ".env").items():
        os.environ.setdefault(k, v or "")
    from edots.workings.portals import myntra_ads as ma
    cookies = ma.parse_cookies(text)
    if not cookies.get("erp.at") and not cookies.get("session"):
        print(f"{ADS}: no Myntra Ads login cookies (erp.at / session) in {where}.")
        return False
    ads = ma.MyntraAds(cookies)
    try:
        accounts = ads.boot()
    except ma.SessionExpired as exc:
        print(f"{ADS}: Myntra did not accept the login in {where}: {exc}")
        return False
    names = [ads.details(a).name or a.ad_account for a in accounts]
    now = ads.cookies()
    (ROOT / "myntra_session_ads.json").write_text(json.dumps(
        {"savedAt": datetime.now().isoformat(timespec="seconds"), "source": "owner",
         "cookie": "; ".join(f"{k}={v}" for k, v in now.items())}), encoding="utf-8")
    print(f"{ADS}: Myntra Ads login OK, {len(accounts)} ad account(s): {', '.join(names)}")
    if not push_it:
        return True
    saved = ma.save_session(now, source="owner")
    print("Saved on the worker." if saved else "NOT saved on the worker (DASHBOARD_URL / DASHBOARD_TOKEN, or the worker "
          "is not deployed yet): only myntra_session_ads.json here.")
    return saved


def save(account: str, text: str, where: str, push_it: bool) -> bool:
    """Check one login's cookies and save them; True when saved."""
    if account == ADS:
        return save_ads(text, where, push_it)
    if "erp.at" not in text and "session" not in text:
        print(f"{account}: no portal login cookies in {where} (see the top of this script)")
        return False
    try:
        session = parse_session(text)
        portal = MyntraPortal(session)
        portal.check()
    except SessionExpired as exc:
        print(f"{account}: the cookies in {where} are not logged in ({exc}). Copy them again while logged in.")
        return False
    pid = portal.partner_id()
    if pid and pid != ACCOUNTS[account]:
        other = next((a for a, p in ACCOUNTS.items() if p == pid), str(pid))
        print(f"{account}: the login in {where} is for {other} ({pid}), not {account} ({ACCOUNTS[account]}). Nothing saved.")
        return False
    cookies = portal.cookies() or session.cookies      # as renewed by the check
    data = {"savedAt": datetime.now().isoformat(timespec="seconds"), "source": "script", "cookies": cookies}
    out = json.dumps(data, separators=(",", ":"))
    path = ROOT / ("myntra_session.json" if account == "MAIN" else f"myntra_session_{account.lower()}.json")
    path.write_text(out, encoding="utf-8")
    print(f"{account}: logged in ({pid or 'partner id not shown'}), {len(cookies)} cookies saved to {path.name}")
    return push(out, account) if push_it else True


def main(argv: list[str]) -> int:
    push_it = "--no-push" not in argv
    args = [a for a in argv if a != "--no-push"]
    if args and args[0].upper() not in LOGINS:
        print(f"Usage: python scripts/myntra/myntra_session.py [{'|'.join(LOGINS)}] [FILE]")
        return 2
    if len(args) > 1:                       # one account, from the file given
        source = Path(args[1])
        if not source.is_file():
            print(f"{source} not found")
            return 1
        return 0 if save(args[0].upper(), source.read_text(encoding="utf-8-sig"), source.name, push_it) else 1
    accounts = [args[0].upper()] if args else LOGINS
    done, tried = 0, 0
    for account in accounts:
        source = DROP / f"{account.lower()}.txt"
        if source.is_file():
            text, where = source.read_text(encoding="utf-8-sig"), f"scripts/myntra/{source.name}"
        elif args:                          # one account named, no file: the clipboard
            text, where = clipboard(), "the clipboard"
        else:
            continue
        tried += 1
        done += save(account, text, where, push_it)
    if not tried:
        print("Nothing to do: put the copied request headers in scripts/myntra/main.txt, dbcc.txt, fmcc.txt, exim.txt or ads.txt")
        return 1
    print(f"{done} of {tried} account(s) saved." + (" Delete the .txt files now: they hold live logins." if done else ""))
    return 0 if done == tried else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
