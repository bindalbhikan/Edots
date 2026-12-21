"""The `edots-py` command (also `python -m edots`).

  edots-py serve                 run the agent on this machine: PC, server / VPS, Mac, Android (Termux)
  edots-py watch --run-id <id>   check a finished bot run, tell Telegram only when something is wrong
  edots-py chat --text "<msg>"   answer the owner's Telegram message
  edots-py check                 read agent.toml and the tools, print what was found
  edots-py version
"""
from __future__ import annotations

import platform
import sys
from importlib import import_module

from . import __version__

COMMANDS = {"serve": "edots.host.polling", "watch": "edots.agents.watch", "chat": "edots.agents.chat"}


def check() -> int:
    from .agents.chat import tools
    from .core import config
    cfg = config.get()
    print(f"config:  {config.find()}")
    print(f"company: {cfg.company}")
    print(f"repo:    {cfg.repo or '(not set)'}")
    from .core import llm
    spec, tier, order = llm.settings()
    print(f"model:   {spec} ({tier}); tried in order: {', '.join(str(c) for c in llm.choices()) or 'none: no key set'}")
    print(f"actions: {', '.join(cfg.actions) or '(none)'}")
    print(f"tools:   {', '.join(t.__name__ for t in tools())}")
    print(f"python:  {platform.python_version()} on {platform.system()} {platform.machine()}")
    return 0


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    cmd = argv[0] if argv else ""
    if cmd in COMMANDS:
        return import_module(COMMANDS[cmd]).main(argv[1:])
    if cmd == "check":
        return check()
    if cmd in ("version", "--version"):
        print(f"edots-py {__version__}")
        return 0
    print(__doc__)
    return 0 if cmd in ("-h", "--help") else 2
