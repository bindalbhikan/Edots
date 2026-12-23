"""workings/login_check: every portal login checked at 8 AM; Telegram only when one needs the owner."""
from datetime import datetime

from edots.workings.login_check import pipeline as lc
from edots.workings.portals import myntra, myntra_ads

NOW = datetime(2026, 12, 15, 8, 0)


def _fake_checks(monkeypatch, **results):
    """Replace every portal check: a name -> list[Login] or an exception to raise."""
    def make(name):
        def check(*_):
            got = results.get(name, [lc.Login(name, lc.OK)])
            if isinstance(got, Exception):
                raise got
            return got
        return check
    checks = [(name, make(name)) for name, _ in lc.CHECKS]
    monkeypatch.setattr(lc, "CHECKS", checks)


def test_nothing_is_sent_when_every_login_works(monkeypatch):
    _fake_checks(monkeypatch)
    assert lc.message(lc.check_all(NOW), NOW) == ""


def test_an_ended_login_is_told_with_what_to_do(monkeypatch):
    _fake_checks(monkeypatch, **{"Myntra Ads": myntra_ads.SessionExpired(
        "Myntra Ads login ended (HTTP 403 on /boot/mintadvantage): sign in again")})
    logins = lc.check_all(NOW)
    ads = next(x for x in logins if x.name == "Myntra Ads")
    assert ads.state == lc.ENDED and "Connect beside Myntra Ads" in ads.todo
    text = lc.message(logins, NOW)
    assert text.startswith("🔐 <b>Portal logins · 15 Dec, 08:00 AM</b>\n<i>1 ended</i>")
    assert "❌ <b>Myntra Ads</b>: The Myntra Ads login has ended" in text and "✅ <i>Working: Myntra, OMSGuru" in text


def test_a_portal_that_could_not_be_checked_is_named_not_called_fine(monkeypatch):
    _fake_checks(monkeypatch, AJIO=ConnectionError("Read timed out"))
    logins = lc.check_all(NOW)
    ajio = next(x for x in logins if x.name == "AJIO")
    assert ajio.state == lc.UNSURE and "could not be checked" in ajio.detail
    assert "1 not checked" in lc.message(logins, NOW)


def test_a_refused_password_counts_as_ended():
    login = lc.judged("Flipkart", RuntimeError("Flipkart login failed: HTTP 200 {'code': 4001}"))
    assert login.state == lc.ENDED and "FLIPKART_EMAIL" in login.todo
    missing = lc.judged("SRM", RuntimeError("SRM_USERNAME / SRM_PASSWORD not set"))
    assert missing.state == lc.UNSURE and "SRM_USERNAME" in missing.todo


class _Portal:
    def __init__(self, session, ok=True, partner=19170):
        self.ok, self.partner = ok, partner

    def check(self):
        if not self.ok:
            raise myntra.SessionExpired("portal answered HTTP 401: logged out")

    def partner_id(self):
        return self.partner


def test_myntra_accounts_one_by_one(monkeypatch):
    saved = {"MAIN": "s", "DBCC": "s", "FMCC": "", "EXIM": "s"}
    monkeypatch.setattr(myntra, "from_worker", lambda env, account: saved[account])
    monkeypatch.setattr(myntra, "parse_session", lambda text: myntra.Session(cookies=[], saved_at=None))
    portals = {"MAIN": _Portal(None), "DBCC": _Portal(None, ok=False), "EXIM": _Portal(None, partner=109704)}
    order = iter(["MAIN", "DBCC", "EXIM"])
    monkeypatch.setattr(myntra, "MyntraPortal", lambda session: portals[next(order)])
    monkeypatch.setattr(myntra, "expiry_warning", lambda session, warn, now: "")
    got = {x.name: x for x in lc.myntra_accounts(NOW)}
    assert got["Myntra MAIN"].state == lc.OK and got["Myntra EXIM"].state == lc.OK
    assert got["Myntra DBCC"].state == lc.ENDED and "Connect beside Myntra DBCC" in got["Myntra DBCC"].todo
    assert "Telegram:" not in got["Myntra DBCC"].todo
    assert got["Myntra FMCC"].state == lc.ENDED and "Connect beside Myntra FMCC" in got["Myntra FMCC"].todo


def test_one_account_can_be_looked_at_alone(monkeypatch):
    """The dashboard's Connect asks for the one login that was made new ("myntra dbcc"), not for all four."""
    asked = []
    monkeypatch.setattr(lc, "CHECKS", [("Myntra", lc.myntra_accounts), ("Myntra Ads", lambda: asked.append("ads") or []),
                                       ("Myntra API", lambda: asked.append("api") or []), ("AJIO", lambda: asked.append("ajio") or [])])
    monkeypatch.setattr(myntra, "from_worker", lambda env, account: asked.append(account) or "")
    assert [x.name for x in lc.check_all(NOW, {"myntra dbcc"})] == ["Myntra DBCC"] and asked == ["DBCC"]
    asked.clear()
    lc.check_all(NOW, {"myntra", "ajio"})
    assert asked == [*myntra.ACCOUNTS, "ajio"]
    asked.clear()
    lc.check_all(NOW, {"myntra api main", "myntra ads", "myntra exim"})
    assert asked == ["EXIM", "ads", "api"]


def test_a_myntra_login_running_out_soon_is_a_warning(monkeypatch):
    monkeypatch.setattr(myntra, "ACCOUNTS", {"MAIN": 19170})
    monkeypatch.setattr(myntra, "from_worker", lambda env, account: "s")
    monkeypatch.setattr(myntra, "parse_session", lambda text: myntra.Session(cookies=[], saved_at=None))
    monkeypatch.setattr(myntra, "MyntraPortal", lambda session: _Portal(None))
    monkeypatch.setattr(myntra, "expiry_warning", lambda session, warn, now: "Myntra portal session expires 16 Dec 10:00 (in 1 day(s))")
    [main] = lc.myntra_accounts(NOW)
    assert main.state == lc.SOON and "Connect beside Myntra MAIN" in main.todo


def test_a_flipkart_server_error_is_not_told_as_a_refused_password():
    login = lc.judged("Flipkart", RuntimeError("Flipkart login failed: HTTP 500 {'code': 500}"))
    assert login.state == lc.UNSURE and "FLIPKART_EMAIL" not in login.todo


def test_the_results_go_to_the_connectors_screen_and_never_fail_the_run(monkeypatch):
    from edots.core import http

    sent = []

    class _Answer:
        status_code = 200

    def fake_request(method, url, **kw):
        sent.append((method, url, kw["json"], kw["headers"]))
        return _Answer()

    settings = {"DASHBOARD_URL": "https://worker.example/", "DASHBOARD_TOKEN": "tok"}
    monkeypatch.setattr(lc, "env", lambda name, default="": settings.get(name, default))
    monkeypatch.setattr(http, "request", fake_request)
    logins = [lc.Login("Myntra DBCC", lc.ENDED, "logged out", "Connect"), lc.Login("AJIO", lc.OK)]
    assert lc.send_portal_status(logins) is True
    method, url, body, headers = sent[0]
    assert (method, url) == ("PUT", "https://worker.example/api/edots/connectors/portal-status")
    assert body == {"full": True, "logins": [
        {"name": "Myntra DBCC", "state": "ended", "detail": "logged out", "todo": "Connect", "seller": str(myntra.SELLERS["DBCC"])},
        {"name": "AJIO", "state": "ok", "detail": "", "todo": "", "seller": ""}]}
    assert headers == {"Authorization": "Bearer tok"}

    def down(*_a, **_k):
        raise ConnectionError("worker down")
    monkeypatch.setattr(http, "request", down)
    assert lc.send_portal_status(logins) is False
    settings.clear()
    assert lc.send_portal_status(logins) is False


def test_run_sends_the_results_even_when_every_login_works(monkeypatch):
    _fake_checks(monkeypatch)
    got = []
    monkeypatch.setattr(lc, "send_portal_status", lambda logins, full: got.append((len(logins), full)) or True)

    class _Args:
        only = "ajio"
        no_telegram = True
    assert lc.run(_Args()) == 0
    assert got == [(1, False)]
    _Args.only = ""
    assert lc.run(_Args()) == 0
    assert got[-1] == (len(lc.CHECKS), True)
