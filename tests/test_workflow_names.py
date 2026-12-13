"""Workflow names: grouped in the Actions tab ("Group - What it does"), and every workflow_run list names a
workflow that exists (a renamed workflow would otherwise silently stop the watcher, the AI fix or the business
report that follows it)."""
import re
from pathlib import Path

import pytest

yaml = pytest.importorskip("yaml")

WF = Path(__file__).resolve().parents[1] / ".github" / "workflows"
GROUPS = {"Agent", "AJIO", "Flipkart", "Myntra", "OMSGuru", "Ops", "Reports", "Dev"}


def names() -> dict[str, str]:
    return {p.name: yaml.safe_load(p.read_text(encoding="utf-8"))["name"] for p in sorted(WF.glob("*.yml"))}


def test_every_workflow_name_starts_with_its_group():
    for file, name in names().items():
        group, sep, rest = name.partition(" - ")
        assert sep and rest and group in GROUPS, f"{file}: {name!r} should read 'Group - What it does'"


def test_workflow_names_are_unique():
    all_names = list(names().values())
    assert len(all_names) == len(set(all_names))


def test_every_followed_workflow_exists():
    known = set(names().values())
    for path in sorted(WF.glob("*.yml")):
        text = path.read_text(encoding="utf-8")
        on = yaml.safe_load(text).get(True) or {}
        followed = (on.get("workflow_run") or {}).get("workflows", []) if isinstance(on, dict) else []
        for name in followed:
            assert name in known, f"{path.name} follows {name!r}, which no workflow is called"
        for name in re.findall(r"workflow_run\.name [!=]= '([^']+)'", text):
            assert name in known, f"{path.name} compares with {name!r}, which no workflow is called"
