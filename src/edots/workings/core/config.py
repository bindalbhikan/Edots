"""Settings shared by every bot: one .env at the project root, read once.

Every bot reads its settings through env() / flag() / num(), so a value set in
GitHub Secrets (Actions) or in the local .env behaves the same way.
"""
from __future__ import annotations

import os
from pathlib import Path

from edots.core.paths import output_root

def _project_root() -> Path:
    """The project folder the bots read .env and tracking_config.json in: ULTRON_ROOT, else
    the nearest folder from the current one up that holds agent.toml, else the current folder."""
    if os.getenv("ULTRON_ROOT"):
        return Path(os.environ["ULTRON_ROOT"]).resolve()
    here = Path.cwd().resolve()
    return next((f for f in (here, *here.parents) if (f / "agent.toml").is_file()), here)


ROOT = _project_root()
OUTPUT = output_root()                 # never inside the source code (edots/core/paths.py)

TRUE = ("1", "true", "yes", "on")
FALSE = ("0", "false", "no", "off")


def env(name: str, default: str = "") -> str:
    """The setting, or `default` when it is missing or blank. GitHub passes an unset
    repository variable as an empty string, which must not wipe out the default."""
    return (os.getenv(name) or "").strip() or default


def required(name: str) -> str:
    """A setting the run cannot go on without, such as a Drive id (never in this public repo)."""
    value = env(name)
    if not value:
        raise RuntimeError(f"Setting {name} is missing: set it as a GitHub variable or in .env")
    return value


def agent_work_id() -> str:
    """The Drive folder AGENT WORK."""
    return required("AGENT_WORK_FOLDER_ID")


def flag(name: str, default: bool = False) -> bool:
    """A yes/no setting. Anything that is not clearly yes or no keeps the default."""
    value = env(name).lower()
    if value in TRUE:
        return True
    if value in FALSE:
        return False
    return default


def num(name: str, default: int) -> int:
    try:
        return int(env(name) or default)
    except ValueError:
        return default


def csv_list(name: str, default: str = "") -> list[str]:
    return [x.strip() for x in env(name, default).split(",") if x.strip()]


def load_dotenv() -> None:
    """Load ROOT/.env without overriding variables already set (GitHub Actions)."""
    try:
        from dotenv import load_dotenv as _load
    except ImportError:
        return
    _load(ROOT / ".env", override=False)


def setup_logging() -> None:
    """The agent's own logging setup (one place: utf-8 console, format, httpx URLs kept out)."""
    from edots.core.runtime import setup_logging as _setup
    _setup()


def output_dir(bot: str) -> Path:
    """output/<bot>/, created on demand; uploaded as the run's artifact on GitHub."""
    path = OUTPUT / bot
    path.mkdir(parents=True, exist_ok=True)
    return path
