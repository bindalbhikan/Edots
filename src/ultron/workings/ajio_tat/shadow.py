"""What a Python AJIO TAT run read, decided and made, saved for the Rust port's shadow run (rust/docs/ajio-tat.md).

On only when AJIO_TAT_SHADOW is 1 (the GitHub workflow sets it). The run writes output/ajio_tat/shadow/bundle.json:
every input the run's rules read (the master as loaded, the OMSGuru lines and history, the courier tracking, the ERP
label prints, the AJIO order report's pickup columns, the pickup ticket ids and courier checks, the clock at each
step) and what Python made of them (the master, the ticket decisions, the Telegram texts). The Rust build
(`ultron ajio-tat --shadow`) runs the same rules on the same inputs and lists every cell where it differs.

Recording never changes the run: every step is guarded, and a failure only logs a warning and turns recording off.
The bundle holds order data, so it stays in the run's output folder (encrypted by scripts/github/ci_run.sh).
"""
from __future__ import annotations

import json
import logging
from datetime import date, datetime
from pathlib import Path

from ..core.config import env

log = logging.getLogger("bindal.ajio_tat.shadow")

VERSION = 1


def encode(value):
    """A value as JSON: a Polars table as {"columns", "dtypes", "rows"}, a time as "YYYY-MM-DD HH:MM:SS.ffffff"."""
    import polars as pl
    if isinstance(value, pl.DataFrame):
        rows = [[encode(v) for v in row] for row in value.iter_rows()]
        return {"columns": value.columns, "dtypes": [str(t) for t in value.dtypes], "rows": rows}
    if isinstance(value, datetime):
        return value.strftime("%Y-%m-%d %H:%M:%S.%f")
    if isinstance(value, date):
        return value.strftime("%Y-%m-%d")
    if isinstance(value, dict):
        return {str(k): encode(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [encode(v) for v in value]
    if isinstance(value, (set, frozenset)):
        return sorted(encode(v) for v in value)
    if value is None or isinstance(value, (str, bool, int, float)):
        return value
    return str(value)


class Recorder:
    def __init__(self) -> None:
        self.on = env("AJIO_TAT_SHADOW", "").lower() in ("1", "true", "yes")
        self.data: dict = {"version": VERSION}

    def put(self, key: str, value) -> None:
        if not self.on:
            return
        try:
            self.data[key] = encode(value)
        except Exception as exc:  # noqa: BLE001 - recording never stops the run
            log.warning("Shadow bundle: %s not recorded (%s); recording off", key, exc)
            self.on = False

    def now(self, key: str) -> datetime:
        """datetime.now(), recorded as `key`: the clock a rule read."""
        t = datetime.now()
        self.put(key, t)
        return t

    def save(self, folder: Path) -> None:
        if not self.on:
            return
        try:
            folder.mkdir(parents=True, exist_ok=True)
            path = folder / "bundle.json"
            path.write_text(json.dumps(self.data, ensure_ascii=False), encoding="utf-8")
            log.info("Shadow bundle saved: %s (%d keys)", path, len(self.data))
        except Exception as exc:  # noqa: BLE001
            log.warning("Shadow bundle not saved: %s", exc)


REC = Recorder()


def reset() -> Recorder:
    """A fresh recorder for one run (the env is read again)."""
    global REC
    REC = Recorder()
    return REC
