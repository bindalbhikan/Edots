"""Telegram messages from the agent (Bot API): TELEGRAM_BOT_TOKEN, TELEGRAM_CHAT_ID (comma-separated
chats allowed). Long messages are cut on line boundaries; a part Telegram refuses as HTML is sent
as plain text instead of being lost.
"""
from __future__ import annotations

import html
import logging
import re
import time

from ..core import http

from ..core.config import env

log = logging.getLogger("edots")
MAX_LEN = 4000  # Telegram hard limit is 4096
API = "https://api.telegram.org/bot{token}/{method}"
TAG = re.compile(r"<(/?)(b|strong|i|em|u|s|code|pre|a)(\s[^>]*)?>", re.I)


def esc(value) -> str:
    return html.escape(str(value))


def md(text: str) -> str:
    """A model's light markdown as Telegram HTML: **bold**, `code`, "- " / "* " bullets, # headings,
    and | table | rows | as "a · b" lines (a table does not fit a phone); everything else escaped.
    Every tag opens and closes on one line, so a message can be cut at any line."""
    out = []
    for line in esc(text).splitlines():
        if re.fullmatch(r"\s*\|?[\s:|-]*-[\s:|-]*\|?\s*", line):        # |---|---| separator row
            continue
        if line.strip().startswith("|"):
            line = " · ".join(c.strip() for c in line.strip().strip("|").split("|") if c.strip())
        line = re.sub(r"^\s{0,3}#{1,6}\s*(.+)$", r"<b>\1</b>", line)
        line = re.sub(r"^(\s*)[-*]\s+", r"\1• ", line)
        line = re.sub(r"`([^`]+)`", r"<code>\1</code>", line)
        out.append(re.sub(r"\*\*(.+?)\*\*", r"<b>\1</b>", line).rstrip())
    return "\n".join(out)


def parts(text: str, limit: int = MAX_LEN) -> list[str]:
    out, cur = [], ""
    for line in text.splitlines(keepends=True):
        while len(line) > limit:
            out, cur, line = out + ([cur] if cur else []) + [line[:limit]], "", line[limit:]
        if len(cur) + len(line) > limit:
            out.append(cur)
            cur = ""
        cur += line
    return [p for p in out + [cur] if p.strip()]


def split_html(text: str, limit: int = MAX_LEN) -> list[str]:
    """Cut text into parts of at most `limit` characters without breaking HTML tags."""
    if len(text) <= limit:
        return [text]
    parts: list[str] = []
    open_tags: list[tuple[str, str]] = []   # (name, opening tag text)
    current = ""

    def closing() -> str:
        return "".join(f"</{name}>" for name, _ in reversed(open_tags))

    def reopening() -> str:
        return "".join(tag for _, tag in open_tags)

    def track(piece: str) -> None:
        for m in TAG.finditer(piece):
            name = m.group(2).lower()
            if m.group(1):
                for i in range(len(open_tags) - 1, -1, -1):
                    if open_tags[i][0] == name:
                        del open_tags[i]
                        break
            else:
                open_tags.append((name, m.group(0)))

    lines = text.split("\n")
    for n, line in enumerate(lines):
        piece = line + ("\n" if n < len(lines) - 1 else "")
        # one line longer than a whole message: cut it outside entities (&amp;) and tags
        while len(piece) > limit // 2:
            cut = limit // 2
            amp, lt = piece.rfind("&", 0, cut), piece.rfind("<", 0, cut)
            if amp > piece.rfind(";", 0, cut):
                cut = amp
            if lt > piece.rfind(">", 0, cut):
                cut = lt
            cut = cut or limit // 2
            head, piece = piece[:cut], piece[cut:]
            if len(current) + len(head) + len(closing()) > limit:
                parts.append(current + closing())
                current = reopening()
            current += head
            track(head)
        if current and len(current) + len(piece) + len(closing()) > limit:
            parts.append(current + closing())
            current = reopening()
        current += piece
        track(piece)
    if current.strip():
        parts.append(current + closing())
    return parts


def _plain(text: str) -> str:
    return html.unescape(re.sub(r"<[^>]+>", "", text))


def _post(token: str, method: str, tries: int = 3, **kw) -> "http.Response | None":
    """POST to the Bot API, the one sender of the agent and the bots (docs/CENTRALISE.md step 3). A dropped
    connection or a timeout is tried again (14 Nov 2026: a GitHub runner's sendMessage got "Connection reset by
    peer" once and the report message was lost); waits 5, 10 s (edots.core.retry); a file sent again starts
    from its first byte; any other request error is not tried again. None when not sent."""
    from ..core.retry import retry_call

    def once() -> "http.Response":
        for f in (kw.get("files") or {}).values():
            fh = f[1] if isinstance(f, tuple) else f
            if hasattr(fh, "seek"):
                fh.seek(0)
        return http.post(API.format(token=token, method=method), timeout=120, **kw)

    try:
        return retry_call(once, tries=tries, wait=lambda n: 5 * n, on=http.PASSING,
                          log=log, what=f"Telegram {method}", sleep=lambda s: time.sleep(s))
    except http.PASSING as exc:
        log.error("Telegram %s failed after %d tries: %s", method, tries, exc)
        return None
    except http.FAILED as exc:
        log.error("Telegram %s failed: %s", method, exc)
        return None


class WebhookSet(RuntimeError):
    """The bot is answered through a webhook (a worker); it cannot also be polled."""


class OtherInstance(RuntimeError):
    """Another poller took the bot (Telegram allows one at a time)."""


class BadAnswer(RuntimeError):
    """Telegram (or a proxy in front of it) answered with something that is not a Bot API answer."""


def chats() -> list[str]:
    """The owner's chats: TELEGRAM_CHAT_ID, comma-separated."""
    return [c.strip() for c in env("TELEGRAM_CHAT_ID").split(",") if c.strip()]


def call(method: str, **payload) -> dict | None:
    """One Bot API call; its `result`, or None when it failed (logged)."""
    r = _post(env("TELEGRAM_BOT_TOKEN"), method, json=payload)
    if r is None:
        return None
    data = http.json_of(r) if r.headers.get("content-type", "").startswith("application/json") else {}
    if not data.get("ok"):
        log.error("Telegram %s: %s %s", method, r.status_code, str(data or r.text)[:300])
        return None
    return data.get("result")


def send_buttons(chat: str, text: str, rows: list[list[tuple[str, str]]]) -> dict | None:
    """A message with inline buttons: rows of (label, callback data)."""
    return call("sendMessage", chat_id=chat, text=text[:MAX_LEN], parse_mode="HTML", disable_web_page_preview=True,
                reply_markup={"inline_keyboard": [[{"text": t, "callback_data": d} for t, d in row] for row in rows]})


def updates(offset: int, timeout: int = 50) -> list[dict]:
    """New messages and button taps (long polling). Raises RuntimeError when Telegram refuses,
    e.g. 409 while the bot has a webhook (a worker) set: polling and a webhook cannot share a bot."""
    token = env("TELEGRAM_BOT_TOKEN")
    try:
        r = http.get(API.format(token=token, method="getUpdates"), timeout=timeout + 15,
                         params={"offset": offset, "timeout": timeout, "allowed_updates": '["message","callback_query"]'})
    except http.FAILED as exc:
        log.warning("Telegram getUpdates: %s", exc)
        return []
    if r.status_code == 409 and "webhook" in r.text.lower():
        raise WebhookSet("this bot has a webhook set (a worker answers it): use a separate bot for "
                         "edots-py serve, or remove the webhook first")
    if r.status_code == 409:
        raise OtherInstance("another edots-py serve is polling this bot")
    if not http.ok(r):
        raise RuntimeError(f"Telegram getUpdates: {r.status_code} {r.text[:200]}")
    try:
        data = http.json_of(r)
    except ValueError as exc:      # an HTML error page from a proxy or Telegram's edge, with status 200
        raise BadAnswer(f"Telegram getUpdates answered with something that is not JSON: {r.text[:200]!r}") from exc
    if not isinstance(data, dict) or not isinstance(data.get("result", []), list):
        raise BadAnswer(f"Telegram getUpdates answered with no update list: {str(data)[:200]}")
    return data.get("result", [])


PHOTO = {".png", ".jpg", ".jpeg", ".webp"}
PHOTO_MAX = 10 * 1024 * 1024      # Bot API: a photo up to 10 MB; anything larger goes as a document
FILE_MAX = 50 * 1024 * 1024       # Bot API: a document up to 50 MB


def send_file(path, chat: str | int | None = None, caption: str = "") -> bool:
    """Send one file to one chat, or to every chat in TELEGRAM_CHAT_ID: a picture once, as a photo (inline),
    anything else as a document."""
    from pathlib import Path
    path = Path(path)
    token = env("TELEGRAM_BOT_TOKEN")
    targets = [str(chat)] if chat else chats()
    if not token or not targets:
        log.warning("Telegram not configured - %s not sent", path.name)
        return False
    size = path.stat().st_size
    if size > FILE_MAX:
        log.error("Telegram: %s is %d bytes, over the 50 MB limit", path.name, size)
        return False
    caption = split_html(caption, 1000)[0] if caption else ""
    photo = path.suffix.lower() in PHOTO and size <= PHOTO_MAX
    ok = True
    for target in targets:
        # one message per file (owner, 1 Dec 2026): a picture only as a photo, no second "Full size" copy
        sends = [("sendPhoto", "photo", caption)] if photo else [("sendDocument", "document", caption)]
        for method, field, text in sends:
            with path.open("rb") as fh:
                r = _post(token, method, data={"chat_id": target, "caption": text, "parse_mode": "HTML"},
                          files={field: (path.name, fh)})
            if not http.ok(r):
                ok = False
                if r is not None:
                    log.error("Telegram %s to %s failed: %s %s", method, target, r.status_code, r.text[:300])
    return ok


def send(text: str, chat: str | int | None = None) -> bool:
    """Send to one chat, or to every chat in TELEGRAM_CHAT_ID."""
    token = env("TELEGRAM_BOT_TOKEN")
    targets = [str(chat)] if chat else chats()
    if not token or not targets:
        log.warning("Telegram not configured (TELEGRAM_BOT_TOKEN / TELEGRAM_CHAT_ID) - message printed instead")
        print(text)
        return False
    ok = True
    for chat in targets:
        for part in parts(text):
            r = _post(token, "sendMessage", json={"chat_id": chat, "text": part, "parse_mode": "HTML",
                                                  "disable_web_page_preview": True})
            if r is not None and r.status_code == 400 and "parse" in r.text.lower():
                log.warning("Telegram refused the HTML (%s); sending as plain text", r.text[:200])
                r = _post(token, "sendMessage", json={"chat_id": chat, "text": _plain(part)[:4096],
                                                      "disable_web_page_preview": True})
            if not http.ok(r):
                ok = False
                if r is not None:
                    log.error("Telegram send to %s failed: %s %s", chat, r.status_code, r.text[:300])
    return ok
