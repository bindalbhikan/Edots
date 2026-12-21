"""What a Python run read and answered, saved for its Rust port's shadow run (rust/docs/shadows.md).

On only when RUST_SHADOW is 1 (the bot workflows set it). A bot starts one recorder per run (`start("morning")`),
puts what its rules read and what they made of it, and saves it as output/shadow/<bot>/bundle.json. The prebuilt
Rust `ultron shadow <bot> --dir output/shadow/<bot>` runs the same rules on the same inputs and lists every value
where it differs (scripts/github/ci_run.sh). AJIO TAT keeps its own recorder (ajio_tat/shadow.py, same encoding).

Recording never changes the run: every step is guarded, and a failure only logs a warning and turns recording off.
The bundle holds order data, so it stays in the run's output folder (encrypted by scripts/github/ci_run.sh).
"""
from __future__ import annotations

import json
import logging
from datetime import date, datetime

from .config import TRUE, env, output_dir

log = logging.getLogger("bindal.rust_shadow")

VERSION = 1


def encode(value):
    """A value as JSON: a Polars table as {"columns", "dtypes", "rows"}, a time as "YYYY-MM-DD HH:MM:SS.ffffff",
    a date as "YYYY-MM-DD"; a tuple key of a dict as its parts joined by " | "."""
    import polars as pl
    if isinstance(value, pl.DataFrame):
        rows = [[encode(v) for v in row] for row in value.iter_rows()]
        return {"columns": value.columns, "dtypes": [str(t) for t in value.dtypes], "rows": rows}
    if isinstance(value, datetime):
        return value.strftime("%Y-%m-%d %H:%M:%S.%f")
    if isinstance(value, date):
        return value.strftime("%Y-%m-%d")
    if isinstance(value, dict):
        return {(" | ".join(str(encode(p)) for p in k) if isinstance(k, tuple) else str(encode(k))): encode(v)
                for k, v in value.items()}
    if isinstance(value, float) and (value != value or value in (float("inf"), float("-inf"))):
        return str(value)           # NaN / inf: not JSON; the Rust side reads the text back as the number
    if isinstance(value, (list, tuple)):
        return [encode(v) for v in value]
    if isinstance(value, (set, frozenset)):
        return sorted(encode(v) for v in value)
    if value is None or isinstance(value, (str, bool, int, float)):
        return value
    return str(value)


def pairs(mapping: dict) -> list:
    """A dict as [[key, value], ...]: keeps the order Python iterated it in (a JSON object does not)."""
    return [[k, v] for k, v in mapping.items()]


class Recorder:
    def __init__(self, bot: str = "") -> None:
        self.bot = bot
        self.on = bool(bot) and env("RUST_SHADOW", "").lower() in TRUE
        self.data: dict = {"version": VERSION, "bot": bot}

    def put(self, key: str, value) -> None:
        if not self.on:
            return
        try:
            self.data[key] = encode(value)
        except Exception as exc:  # noqa: BLE001 - recording never stops the run
            log.warning("Shadow bundle: %s not recorded (%s); recording off", key, exc)
            self.on = False

    def add(self, key: str, value) -> None:
        """Append `value` to the list `key` (one entry per portal, per file, ...)."""
        if not self.on:
            return
        try:
            self.data.setdefault(key, []).append(encode(value))
        except Exception as exc:  # noqa: BLE001 - recording never stops the run
            log.warning("Shadow bundle: %s not recorded (%s); recording off", key, exc)
            self.on = False

    def now(self, key: str) -> datetime:
        """datetime.now(), recorded as `key`: the clock a rule read."""
        t = datetime.now()
        self.put(key, t)
        return t

    def settings(self, *names: str) -> None:
        """The settings the rules read, as env() saw them in this run."""
        self.put("env", {**self.data.get("env", {}), **{n: env(n) for n in names}})

    def save(self) -> None:
        if not self.on:
            return
        try:
            path = output_dir(f"shadow/{self.bot}") / "bundle.json"
            path.write_text(json.dumps(self.data, ensure_ascii=False), encoding="utf-8")
            log.info("Shadow bundle saved: %s (%d keys)", path, len(self.data))
        except Exception as exc:  # noqa: BLE001
            log.warning("Shadow bundle not saved: %s", exc)


_REC = Recorder()


def start(bot: str) -> Recorder:
    """A fresh recorder for one run of `bot` (RUST_SHADOW is read again)."""
    global _REC
    _REC = Recorder(bot)
    return _REC


def rec() -> Recorder:
    """The run's recorder (off when no run started one)."""
    return _REC
