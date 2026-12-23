"""scripts/github/change_live.py: the dashboard's Make it live / Take it back / Throw away."""
import importlib.util
import json
import re
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("change_live", ROOT / "scripts/github/change_live.py")
L = importlib.util.module_from_spec(spec)
spec.loader.exec_module(L)
TRIGGERS = json.loads((ROOT / "scripts/github/push_triggers.json").read_text(encoding="utf-8"))
SHA = "a" * 40


def pull(**more):
    return {"number": 12, "title": "Weekly return report", "state": "open", "merged": False, "mergeable": True, "merge_commit_sha": "c" * 40,
            "head": {"sha": SHA, "ref": "ai-change/99", "repo": {"full_name": "o/r"}}, "base": {"ref": "main"}, **more}


def check(name="pytest", status="completed", conclusion="success"):
    return {"name": name, "status": status, "conclusion": conclusion}


def test_only_the_checked_change_the_owner_looked_at_goes_live():
    good = [check(), check("ruff", conclusion="skipped")]
    assert L.refusal(pull(), good, "o/r", "live", SHA) == ""
    for why, args in {
        "not one of this repository": (pull(head={"sha": SHA, "ref": "x", "repo": {"full_name": "someone/r"}}), good),
        "changes to main": (pull(base={"ref": "other"}), good),
        "closed already": (pull(state="closed"), good),
        "clashes": (pull(mergeable=False), good),
        "has not worked out yet": (pull(mergeable=None), good),
        "have not run": (pull(), []),
        "still running": (pull(), [check(), check("ruff", status="in_progress", conclusion=None)]),
        "a check failed: ruff": (pull(), [check(), check("ruff", conclusion="failure")]),
    }.items():
        assert why in L.refusal(*args, "o/r", "live", SHA)
    assert "not the version" in L.refusal(pull(), good, "o/r", "live", "b" * 40)
    # a fork deleted since: GitHub then gives no repository
    assert L.refusal(pull(head={"sha": SHA, "ref": "x", "repo": None}), good, "o/r", "live", SHA)
    assert L.refusal(pull(), [], "o/r", "undo") and not L.refusal(pull(merged=True, state="closed"), [], "o/r", "undo")
    assert not L.refusal(pull(), [], "o/r", "drop")


def test_githubs_path_filters():
    assert L.fits("edots/**", "edots/crates/a/b.rs") and not L.fits("edots/**", "edots2/a")
    assert L.fits("src/edots/workings/myntra_*/**", "src/edots/workings/myntra_tat/pipeline.py")
    assert not L.fits("src/*/x.py", "src/a/b/x.py") and L.fits("run.py", "run.py") and not L.fits("run.py", "runxpy")


def test_what_a_merged_change_starts():
    workflows, targets = L.followers(["src/edots/workings/sale/pipeline.py", "docs/bots/sale.md"], TRIGGERS)
    assert {"tests.yml", "lint.yml", "docs-sync.yml", "rust.yml"} == set(workflows) and targets == []
    workflows, targets = L.followers(["worker/agent.js", "services/app_api/migrations/0099_x.sql", "dashboard/web/main.tsx"], TRIGGERS)
    assert targets == ["migrations", "app-api", "worker", "dashboard"] and "flutter-app.yml" not in workflows
    # shared code: every part built from it; tests and pages of docs are no part of any
    assert L.followers(["worker/guard.js"], TRIGGERS)[1] == ["app-api", "worker", "dashboard"]
    assert L.followers(["services/app_api/test/x.test.ts", "worker/README.md"], TRIGGERS)[1] == []


def test_deploy_parts_name_the_code_they_import_from_elsewhere():
    for target, folder in {"app-api": "services/app_api/src", "worker": "worker", "dashboard": "dashboard/src"}.items():
        for file in (p for p in (ROOT / folder).rglob("*") if p.suffix in (".js", ".ts") and "node_modules" not in p.parts):
            for name in re.findall(r"""from ["'](\.[^"']+)["']""", file.read_text(encoding="utf-8")):
                used = (file.parent / name).resolve().relative_to(ROOT).as_posix()
                assert used.startswith(L.DEPLOY[target]), f"{file.name} imports {used}: add it to DEPLOY[{target!r}]"


def work(monkeypatch, mode, the_pull, files, checks=(), token="", conflict=False):
    calls = []

    def run(*cmd, env=None):
        calls.append((" ".join(cmd), (env or {}).get("GH_TOKEN", "")))
        line = " ".join(cmd)
        if cmd[0] == "git":
            if conflict and " revert " in line:
                raise L.subprocess.CalledProcessError(1, cmd)
            return "c d\n" if "rev-list" in line else "e" * 40 + "\n"
        if "/files" in line:
            return "\n".join(files)
        if "check-runs" in line:
            return json.dumps({"check_runs": list(checks)})
        if "/merge" in line:
            return json.dumps({"merged": True})
        if "state=open&head=" in line:
            return "[]"
        if "-X POST" in line and line.count("/pulls"):
            return json.dumps({"number": 13})
        if line.endswith("/pulls/13"):
            return json.dumps(pull(number=13, mergeable=next(known, True)))
        return json.dumps(the_pull) if line.endswith("/pulls/12") else ""
    known = iter((None, None))                           # GitHub needs a moment for a new pull request
    monkeypatch.setattr(L, "run", run)
    monkeypatch.setattr(L.time, "sleep", lambda s: calls.append((f"wait {s}", "")))
    monkeypatch.setenv("GH_TOKEN", "own")
    monkeypatch.setenv("CHANGE_TOKEN", token)
    return calls, lambda: L.work("o/r", 12, mode, SHA)


def test_live_merges_then_starts_checks_and_deploy(monkeypatch):
    calls, go = work(monkeypatch, "live", pull(), ["worker/agent.js"], [check()])
    said = go()
    assert said.startswith("✅ Change #12 is live") and "worker" in said
    lines = [c for c, _ in calls]
    merged = next(i for i, c in enumerate(lines) if "/merge" in c)
    assert f"sha={SHA}" in lines[merged] and "merge_method=squash" in lines[merged]
    started = [c for c in lines[merged:] if c.startswith("gh workflow run")]
    assert any("tests.yml" in c for c in started) and any("targets=worker" in c for c in started)


def test_nothing_happens_when_it_is_refused(monkeypatch):
    calls, go = work(monkeypatch, "live", pull(), ["worker/agent.js"], [check(conclusion="failure")])
    with pytest.raises(L.Refused, match="a check failed"):
        go()
    assert not any("/merge" in c or "workflow run" in c for c, _ in calls)
    calls, go = work(monkeypatch, "live", pull(merged=True), [])
    assert "live already" in go() and len(calls) == 1


def test_a_workflow_file_needs_its_own_token(monkeypatch):
    files = [".github/workflows/new-report.yml", "run.py"]
    calls, go = work(monkeypatch, "live", pull(), files, [check()])
    with pytest.raises(L.Refused, match="CHANGE_TOKEN"):
        go()
    assert not any("/merge" in c for c, _ in calls)
    calls, go = work(monkeypatch, "live", pull(), files, [check()], token="stronger")
    assert go().startswith("✅")
    assert [t for c, t in calls if "/merge" in c] == ["stronger"]
    assert not any("workflow run" in c for c, _ in calls)          # that merge starts the push workflows by itself


def test_undo_reverts_on_a_branch_of_its_own_and_drop_only_closes(monkeypatch):
    calls, go = work(monkeypatch, "undo", pull(merged=True, state="closed"), ["dashboard/web/main.tsx"])
    assert go().startswith("↩️") and any("undo/12 origin/main" in c for c, _ in calls)
    assert any("pulls/13/merge" in c for c, _ in calls) and any("targets=dashboard" in c for c, _ in calls)
    assert [c for c, _ in calls].count("wait 2") == 2          # merged only once GitHub knew that it can be
    assert not any("HEAD:refs/heads/main" in c for c, _ in calls)
    calls, go = work(monkeypatch, "undo", pull(merged=True, state="closed"), ["run.py"], conflict=True)
    with pytest.raises(L.Refused, match="ask for a change"):
        go()
    assert not any(" push " in c or "/merge" in c for c, _ in calls)
    calls, go = work(monkeypatch, "drop", pull(), [])
    assert go().startswith("🗑️") and any("state=closed" in c for c, _ in calls) and not any("/merge" in c for c, _ in calls)


def test_the_push_trigger_list_is_in_step_with_the_workflows():
    spec = importlib.util.spec_from_file_location("sync_controls", ROOT / "scripts/docs/sync_controls.py")
    sync = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(sync)
    assert sync.push_triggers() == TRIGGERS, "run python scripts/docs/sync_controls.py"
