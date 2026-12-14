"""What a Python Myntra run read and made, saved for the Rust port's shadow run (rust/docs/myntra.md).

On only when MYNTRA_SHADOW is 1 (the Myntra workflows set it). A run records the inputs its rules read (the portal's
answers, the saved reports as read, the sheet rows, the clock) and what Python made of them (tables, sheet rows,
Telegram texts) into output/shadow/<bot>/bundle.json. The Rust build (`ultron myntra <bot> --shadow <dir>`) runs
the same rules on the same inputs and lists every cell where it differs.

Recording never changes the run: every step is guarded, and a failure only logs a warning and turns recording off.
A bundle holds order data, so it stays in the run's output folder (encrypted by scripts/github/ci_run.sh).

    with myntra_shadow.recording("myntra-payment") as rec:
        rec.put("today", today)
"""
from __future__ import annotations

import contextlib
import json
import logging
import math
from datetime import date, datetime
from pathlib import Path

from ...core.paths import output_root
from .config import env

log = logging.getLogger("bindal.myntra_shadow")

VERSION = 1


def encode(value):
    """A value as JSON: a Polars table as {"columns", "dtypes", "rows"}, a time as "YYYY-MM-DD HH:MM:SS.ffffff",
    a date as "YYYY-MM-DD", bytes as {"bytes": hex}, a float that is not a number as the text "NaN" / "inf"."""
    try:
        import polars as pl
    except ImportError:  # pragma: no cover - Polars is a core dependency
        pl = None
    if pl is not None and isinstance(value, pl.DataFrame):
        rows = [[encode(v) for v in row] for row in value.iter_rows()]
        return {"columns": value.columns, "dtypes": [str(t) for t in value.dtypes], "rows": rows}
    if isinstance(value, datetime):
        return value.strftime("%Y-%m-%d %H:%M:%S.%f")
    if isinstance(value, date):
        return value.strftime("%Y-%m-%d")
    if isinstance(value, float) and not math.isfinite(value):
        return str(value)
    if isinstance(value, (bytes, bytearray)):
        return {"bytes": bytes(value).hex()}
    if isinstance(value, dict):
        return {str(k): encode(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [encode(v) for v in value]
    if isinstance(value, (set, frozenset)):
        return sorted((encode(v) for v in value), key=str)
    if value is None or isinstance(value, (str, bool, int, float)):
        return value
    return str(value)


class Recorder:
    """One run's bundle. Off (every call a no-op) unless MYNTRA_SHADOW is 1."""

    def __init__(self, bot: str, on: bool | None = None) -> None:
        self.bot = bot
        self.on = env("MYNTRA_SHADOW", "").lower() in ("1", "true", "yes") if on is None else on
        self.data: dict = {"version": VERSION, "bot": bot}

    def put(self, key: str, value) -> None:
        if not self.on:
            return
        try:
            self.data[key] = encode(value)
        except Exception as exc:  # noqa: BLE001 - recording never stops the run
            log.warning("Shadow bundle %s: %s not recorded (%s); recording off", self.bot, key, exc)
            self.on = False

    def add(self, key: str, value) -> None:
        """Append to the list `key` (one entry per account, per file ...)."""
        if not self.on:
            return
        try:
            self.data.setdefault(key, []).append(encode(value))
        except Exception as exc:  # noqa: BLE001
            log.warning("Shadow bundle %s: %s not recorded (%s); recording off", self.bot, key, exc)
            self.on = False

    def folder(self) -> Path:
        return output_root() / "shadow" / self.bot

    def save(self, folder: Path | None = None) -> None:
        if not self.on:
            return
        try:
            folder = folder or self.folder()
            folder.mkdir(parents=True, exist_ok=True)
            path = folder / "bundle.json"
            path.write_text(json.dumps(self.data, ensure_ascii=False, default=str), encoding="utf-8")
            log.info("Shadow bundle saved: %s (%d keys)", path, len(self.data))
        except Exception as exc:  # noqa: BLE001
            log.warning("Shadow bundle %s not saved: %s", self.bot, exc)


_OFF = Recorder("off", on=False)
_CURRENT: dict[str, Recorder] = {}


def rec(bot: str) -> Recorder:
    """The recorder of the bot's current run (a no-op one outside `recording`)."""
    return _CURRENT.get(bot, _OFF)


@contextlib.contextmanager
def recording(bot: str, on: bool | None = None):
    """One run's recorder; the bundle is saved when the run ends, also when it fails."""
    r = Recorder(bot, on)
    _CURRENT[bot] = r
    try:
        yield r
    finally:
        r.save()
        _CURRENT.pop(bot, None)
