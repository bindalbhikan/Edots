"""Failure alerts (14 Dec 2026): known causes with what to do (core/failures.py), the bot frame's failure message,
the watcher's hints, its logout retry and its time-limit warning (agents/watch.py)."""
import re

from ultron.agents import watch
from ultron.core import config
from ultron.workings.core import failures
from ultron.workings.core.app import failure_message


def test_known_causes_say_what_to_do():
    ads = failures.explain("SessionExpired: Myntra Ads login ended (HTTP 403 on /boot/mintadvantage): sign in again")
    assert ads and ads.portal == "Myntra Ads" and "myntra_session.py ADS" in ads.todo and not ads.again
    dbcc = failures.explain("SessionExpired: no DBCC session saved (python scripts/myntra/myntra_session.py DBCC)")
    assert dbcc and dbcc.portal == "Myntra DBCC" and "myntra_session.py DBCC" in dbcc.todo
    oms = failures.explain("OmsGuruError: Session expired / not logged in (redirected to /login)")
    assert oms and oms.again and not oms.owner
    secret = failures.explain("MissingLogin: AJIO_USERNAME / AJIO_PASSWORD not set")
    assert secret and "AJIO_USERNAME / AJIO_PASSWORD" in secret.todo
    token = failures.explain("MyntraApiError: OMSGuru's Myntra API token for FMCC expired 12 Dec 2026")
    assert token and "FMCC" in token.todo
    assert failures.explain("a value not set") is None
    assert failures.explain("ValueError: something else") is None


def test_the_failure_message_names_the_cause_and_the_step():
    msg = failure_message("Myntra Ads report", RuntimeError("Myntra Ads login ended (HTTP 403 on /boot): sign in"))
    assert "Myntra Ads report failed" in msg and "🔍 Cause: The Myntra Ads login has ended" in msg
    assert "👉 Do: Sign in at advertising.myntra.com" in msg
    plain = failure_message("Sale", ValueError("bad sheet"))
    assert "Cause" not in plain and "bad sheet" in plain


def test_the_watcher_reads_the_known_causes():
    assert config.get().watch_hints == "ultron.workings.core.failures"
    assert "myntra_session.py ADS" in watch.known_hint("ERROR SessionExpired: Myntra Ads login ended (HTTP 403)")
    assert watch.known_hint("ERROR ValueError: something") == ""
    alert = watch.plain_alert({}, ["conclusion failure"],
                              "3 ERROR lines, 3 shown\n10:00:00 ERROR Myntra Ads login ended (HTTP 403 on /x)", "down")
    assert "👉 Known cause: The Myntra Ads login has ended" in alert


def test_a_logout_mid_run_is_retried_once_on_safe_workflows_only():
    info = {"conclusion": "failure", "attempt": 1, "workflow_file": "sale.yml"}
    errors = "12:00:01 ERROR OmsGuruError: Session expired / not logged in (redirected to /login)"
    assert watch.retry_reason(info, errors) == "Session expired / not logged in"
    assert watch.retry_reason({**info, "workflow_file": "ajio-spf.yml"}, errors) == ""   # raises tickets
    assert watch.retry_reason({**info, "attempt": 2}, errors) == ""
    ended = "12:00:01 ERROR SessionExpired: Myntra Ads login ended (HTTP 403 on /boot)"
    assert watch.retry_reason({**info, "workflow_file": "myntra-ads.yml"}, ended) == ""   # only the owner can fix it


def test_time_limits_are_read_from_the_workflows():
    assert watch.time_limit("ajio-spf.yml") == 90
    assert watch.time_limit("myntra-spf.yml") == 140      # RUN_TIMEOUT 140m below timeout-minutes 150
    assert watch.time_limit("no-such.yml") is None


def _run(i, day, minutes, conclusion="success"):
    return {"id": i, "conclusion": conclusion, "minutes": minutes, "started": f"2026-12-{day:02d}T03:30:00Z"}


def test_a_run_near_its_time_limit_is_told():
    info = {**_run(13, 13, 74.0), "workflow_file": "ajio-spf.yml"}
    earlier = [_run(i, i, 45.0) for i in range(5, 13)]
    why = watch.near_limit(info, earlier)
    assert why.startswith("The run took 74 of its 90 minutes (82%); usual 45 min")
    assert watch.near_limit({**info, "minutes": 46.0}, earlier) == ""
    assert watch.near_limit({**info, "conclusion": "failure"}, earlier) == ""


def test_a_run_growing_toward_its_limit_is_told_before_it_gets_there():
    earlier = [_run(i, i, 40.0 + 5 * (i - 5)) for i in range(5, 12)]     # 40 .. 70 min, +5 a day
    info = {**_run(12, 12, 71.0), "workflow_file": "ajio-spf.yml"}       # 79% of 90: under near_limit
    why = watch.near_limit(info, earlier)
    assert "growing about" in why and re.search(r"hits the limit in about \d+ day", why)
    steady = [_run(i, i, 60.0) for i in range(5, 12)]
    assert watch.near_limit({**info, "minutes": 60.0}, steady) == ""


def test_the_time_warning_is_sent_without_the_model(monkeypatch, capsys):
    monkeypatch.setattr(watch.github, "run", lambda run_id: {
        "id": run_id, "workflow": "AJIO - SPF run", "workflow_file": "ajio-spf.yml", "conclusion": "success",
        "minutes": 80.0, "started": "2026-12-14T03:30:00Z", "url": "https://example.invalid/run", "attempt": 1,
        "event": "workflow_dispatch", "commit": "abc"})
    monkeypatch.setattr(watch.github, "runs", lambda wf, n: [_run(i, i, 45.0) for i in range(5, 14)])
    monkeypatch.setattr(watch, "log_text", lambda run_id, pattern=None, tail=0: "0 ERROR lines, 0 shown")
    monkeypatch.setattr(watch.llm, "agent_loop", lambda *a, **k: (_ for _ in ()).throw(AssertionError("no model")))

    class Args:
        run_id, no_telegram = 7, True
    assert watch.run(Args) == 0
    out = capsys.readouterr().out
    assert "⏱" in out and "80 of its 90 minutes" in out and "timeout-minutes in ajio-spf.yml" in out
