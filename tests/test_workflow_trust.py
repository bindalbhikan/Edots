"""The coding agents' workflows: model-written code never runs where a write token is (bug report #8), and
workflow_run jobs act only on this repository's own runs, never a pull request's or a fork's (#26)."""
import re
from pathlib import Path

import pytest

yaml = pytest.importorskip("yaml")

WF = Path(__file__).resolve().parents[1] / ".github" / "workflows"


def load(name: str) -> dict:
    return yaml.safe_load((WF / name).read_text(encoding="utf-8"))


def checkouts(job: dict) -> list[dict]:
    return [s for s in job.get("steps", []) if str(s.get("uses", "")).startswith("actions/checkout")]


def writes(job: dict, wf: dict) -> bool:
    perms = job.get("permissions", wf.get("permissions"))
    return perms == "write-all" or (isinstance(perms, dict) and "write" in perms.values())


@pytest.mark.parametrize("name", ["code-change.yml", "ci-fix.yml"])
def test_the_agent_never_runs_beside_a_write_token(name):
    wf = load(name)
    assert wf["permissions"] == {"contents": "read"}
    agent_jobs = [j for j in wf["jobs"].values()
                  if any("claude-code-action" in str(s.get("uses", "")) or "gemini-cli" in str(s.get("uses", ""))
                         for s in j.get("steps", []))]
    assert agent_jobs
    for job in wf["jobs"].values():
        for c in checkouts(job):
            assert c.get("with", {}).get("persist-credentials") is False
        assert "GH_TOKEN" not in job.get("env", {}) and "GITHUB_TOKEN" not in job.get("env", {})
        if job in agent_jobs:
            assert not writes(job, wf), "the job the agent runs in must hold a read-only token"
        if writes(job, wf):
            # the job that pushes runs no repository code: no setup, no python, no agent
            text = yaml.safe_dump(job)
            assert "./.github/actions/setup" not in text and "python" not in text
            for step in job["steps"]:
                if "GH_TOKEN" in step.get("env", {}):
                    run = step["run"]
                    assert "git push" not in run, "push only through git $GIT_SAFE with an explicit branch refspec"
                    pushes = re.findall(r"push -q origin \"([^\"]+)\"", run)
                    assert pushes and set(pushes) == {"HEAD:refs/heads/$branch"}
                    assert re.findall(r"^\s*branch=(.+)$", run, re.M) in (['"ai-change/${{ github.run_id }}"'],
                                                                         ['"ai-fix/$SLUG-$RUN_ID"'])


@pytest.mark.parametrize("name", ["code-change.yml", "ci-fix.yml"])
def test_git_after_the_agent_ignores_fsmonitor_and_hooks(name):
    wf = load(name)
    for job in wf["jobs"].values():
        steps = job.get("steps", [])
        agent_at = next((i for i, s in enumerate(steps) if "claude-code-action" in str(s.get("uses", ""))), -1)
        start = agent_at if agent_at >= 0 else 0          # the propose job: every git command
        for step in steps[start:]:
            for line in str(step.get("run", "")).splitlines():
                for m in re.finditer(r"(?<![\w-])git (\S+)", line):
                    assert m.group(1) == "$GIT_SAFE", f"{name}: {line.strip()}"
        if any("GIT_SAFE" in str(s.get("run", "")) for s in steps):
            assert job["env"]["GIT_SAFE"] == "-c core.fsmonitor= -c core.hooksPath=/dev/null"


@pytest.mark.parametrize("name", ["agent-chat.yml", "agent-watch.yml", "code-change.yml", "ci-fix.yml"])
def test_agent_checkouts_keep_no_credentials(name):
    for job in load(name)["jobs"].values():
        for c in checkouts(job):
            assert c.get("with", {}).get("persist-credentials") is False


@pytest.mark.parametrize("name", ["agent-watch.yml", "ci-fix.yml"])
def test_workflow_run_jobs_only_trust_this_repositorys_own_runs(name):
    for job_name, job in load(name)["jobs"].items():
        cond = " ".join(str(job.get("if", "")).split())
        if "workflow_run" not in cond and name != "ci-fix.yml":
            continue
        assert "github.event.workflow_run.event != 'pull_request'" in cond, job_name
        assert "github.event.workflow_run.head_repository.full_name == github.repository" in cond, job_name


@pytest.mark.parametrize("name", ["agent-chat.yml", "code-change.yml"])
def test_no_owner_message_or_approved_change_is_dropped(name):
    """GitHub keeps one pending run per concurrency group and cancels the rest (#19): these runs share none."""
    wf = load(name)
    groups = [wf.get("concurrency")] + [j.get("concurrency") for j in wf["jobs"].values()]
    for group in filter(None, groups):
        text = group if isinstance(group, str) else group.get("group", "")
        assert "github.run_id" in text, f"{name}: concurrency group {text!r} is shared between runs"


def test_every_workflow_names_its_token_permissions():
    """A workflow without a permissions block gets the repository's default token, possibly write-all (Low list)."""
    for path in sorted(WF.glob("*.yml")):
        wf = yaml.safe_load(path.read_text(encoding="utf-8"))
        assert "permissions" in wf or all("permissions" in j for j in wf["jobs"].values()), path.name


def test_every_cache_names_files_that_exist():
    """GitHub stops the run when the file a cache goes by is not found, and it does not know {a,b} (23 Dec 2026: the first
    code change ever asked ended there)."""
    root = WF.parents[1]
    for path in WF.glob("*.yml"):
        for job in load(path.name).get("jobs", {}).values():
            for step in job.get("steps", []):
                for name in str((step.get("with") or {}).get("cache-dependency-path", "")).split("\n"):
                    assert not name.strip() or list(root.glob(name.strip())), f"{path.name}: {name}"
