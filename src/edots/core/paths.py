"""Where a run's files go: never inside the source code.

output_root(): EDOTS_OUTPUT when set (GitHub's runner: scripts/github/ci_run.sh sets it to the checkout's output/,
which it encrypts as the run's artifact), else the user's data folder of this machine (platformdirs:
%LOCALAPPDATA%\\eDots\\output on Windows, ~/.local/share/eDots/output on Linux and Termux,
~/Library/Application Support/eDots/output on a Mac). Results, logs and the local caches live there; they hold
customer data and are never in the repository.
"""
from __future__ import annotations

import os
from pathlib import Path


def output_root() -> Path:
    if os.getenv("EDOTS_OUTPUT"):
        return Path(os.environ["EDOTS_OUTPUT"]).expanduser().resolve()
    from platformdirs import user_data_path
    new = user_data_path("eDots", appauthor=False) / "output"
    # the folder's name before 21 Dec 2026: its output moves over once, the first time a run needs it
    old = user_data_path("Ultron", appauthor=False) / "output"
    if not new.exists() and old.is_dir():
        try:
            new.parent.mkdir(parents=True, exist_ok=True)
            old.rename(new)
        except OSError:
            return old
    return new
