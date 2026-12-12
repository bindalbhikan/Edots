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


def _msg(chat, sender, kind="private", text="hello"):
    m = {"chat": {"id": chat, "type": kind}, "text": text}
    if sender is not None:
        m["from"] = {"id": sender}
    return m


def test_only_the_owner_is_admitted(monkeypatch):
    monkeypatch.delenv("ALLOWED_USER_IDS", raising=False)
    monkeypatch.setenv("ALLOWED_CHAT_IDS", "111,-100500")
    owners, users = polling.allowed(), polling.allowed_users()
    assert polling.admitted(_msg(111, 111), owners, users)                       # the owner's private chat
    assert not polling.admitted(_msg(222, 222), owners, users)                   # another chat
    assert polling.admitted(_msg(-100500, 111, "supergroup"), owners, users)     # the owner in the allowed group
    assert not polling.admitted(_msg(-100500, 333, "supergroup"), owners, users)  # anyone else in that group
    assert not polling.admitted(_msg(-100500, None, "supergroup"), owners, users)  # no sender: refused
    monkeypatch.setenv("ALLOWED_USER_IDS", "333")
    assert polling.admitted(_msg(-100500, 333, "supergroup"), polling.allowed(), polling.allowed_users())
    tap = {"from": {"id": 333}, "message": _msg(-100500, 1, "supergroup")}
    assert polling.admitted(tap["message"], owners, {"333"}, sender=tap["from"])


def test_a_command_for_another_bot_is_ignored(monkeypatch):
    sent = []
    monkeypatch.setattr(polling.telegram, "send", lambda text, chat: sent.append(text))
    monkeypatch.setattr(polling, "BOT_NAME", "my_bot")
    polling.on_message(_msg(111, 111, text="/help@other_bot"))
    assert sent == []
    polling.on_message(_msg(111, 111, text="/help@my_bot"))
    assert len(sent) == 1
