"""ultron serve (host/polling.py): one bad Telegram answer never stops the bot (bug report #22), and only the
owner's own messages and taps are acted on, by sender as well as chat (bug report #18)."""
import argparse
import json

import pytest

from ultron.host import polling
from ultron.integrations import telegram


class _Html:
    status_code = 200
    content = b"<html>502 Bad Gateway</html>"
    text = content.decode()
    headers = {"content-type": "text/html"}


def test_a_non_json_answer_is_a_clear_telegram_error(monkeypatch):
    monkeypatch.setenv("TELEGRAM_BOT_TOKEN", "t")
    monkeypatch.setattr(telegram.http, "get", lambda *a, **k: _Html())
    with pytest.raises(telegram.BadAnswer, match="not JSON"):
        telegram.updates(0)


def test_the_poll_loop_survives_any_error(monkeypatch):
    monkeypatch.setenv("TELEGRAM_BOT_TOKEN", "t")
    monkeypatch.setenv("TELEGRAM_CHAT_ID", "111")
    monkeypatch.setattr(polling.approvals, "use_local", lambda: None)
    monkeypatch.setattr(polling.telegram, "call", lambda *a, **k: {"username": "my_bot"})
    monkeypatch.setattr(polling, "ERROR_WAIT", 0)
    calls = []

    def updates(offset, timeout=25):
        calls.append(offset)
        if len(calls) == 1:
            raise json.JSONDecodeError("Expecting value", "<html>", 0)
        if len(calls) == 2:
            raise KeyError("result")
        if len(calls) == 3:
            return [{"no": "update_id"}, {"update_id": 5, "message": {"chat": {"id": 999}, "text": "hi"}}]
        raise KeyboardInterrupt          # ends the test's loop
    monkeypatch.setattr(polling.telegram, "updates", updates)
    with pytest.raises(KeyboardInterrupt):
        polling.serve(argparse.Namespace(workers=1, fallback=False))
    assert calls == [0, 0, 0, 6]          # kept polling after each error; the bad update did not stop the batch
