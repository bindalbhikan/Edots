"""The bots' GitHub Actions runs, read-only: run lists, one run, its decrypted output.

The repo is [github] repo in agent.toml (else GITHUB_REPOSITORY, set in Actions). The token is
GITHUB_TOKEN (in Actions) or GH_TOKEN, else the local git credential for github.com.
"""
from __future__ import annotations

import io
import logging
import re
import shutil
import subprocess
import tarfile
import zipfile
from datetime import datetime
from pathlib import Path

from ..core import http

from ..core import config
from ..core.config import env
from .crypto import decrypt

log = logging.getLogger("edots")

_token: str | None = None


def api() -> str:
    repo = config.get().repo
    if not repo:
        raise RuntimeError("no GitHub repo: set [github] repo in agent.toml")
    return f"https://api.github.com/repos/{repo}"


def token() -> str:
    global _token
    if _token is None:
        _token = env("GITHUB_TOKEN") or env("GH_TOKEN")
        if not _token:
            try:
                out = subprocess.run(["git", "credential", "fill"], input="protocol=https\nhost=github.com\n\n",
                                     capture_output=True, text=True, timeout=20).stdout
                _token = next((ln[9:] for ln in out.splitlines() if ln.startswith("password=")), "")
            except Exception:  # noqa: BLE001 - no git: unauthenticated calls still read a public repo
                _token = ""
    return _token


def get(path: str, **params) -> "http.Response":
    headers = {"Accept": "application/vnd.github+json"}
    if token():
        headers["Authorization"] = f"Bearer {token()}"
    r = http.get(path if path.startswith("http") else f"{api()}{path}", headers=headers,
                     params=params or None, timeout=60)
    r.raise_for_status()
    return r


def _minutes(run: dict) -> float | None:
    try:
        a = datetime.fromisoformat(run["run_started_at"].replace("Z", "+00:00"))
        b = datetime.fromisoformat(run["updated_at"].replace("Z", "+00:00"))
        return round((b - a).total_seconds() / 60, 1)
    except (KeyError, TypeError, ValueError):
        return None


def local_time(utc: str | None) -> str | None:
    """A GitHub time (UTC, "...Z") in this machine's time zone (the seller's: the workflows set TZ), as the
    owner reads it: "2026-11-23 09:30 +0530". The model told the owner UTC times as theirs (23 Nov 2026)."""
    if not utc:
        return None
    try:
        return datetime.fromisoformat(utc.replace("Z", "+00:00")).astimezone().strftime("%Y-%m-%d %H:%M %z")
    except ValueError:
        return None


def brief(run: dict) -> dict:
    return {"id": run["id"], "workflow": run.get("name"), "status": run.get("status"),
            "conclusion": run.get("conclusion"), "event": run.get("event"),
            "started": run.get("run_started_at"), "started_local": local_time(run.get("run_started_at")),
            "minutes": _minutes(run),
            "commit": (run.get("head_sha") or "")[:7], "url": run.get("html_url"),
            "attempt": int(run.get("run_attempt") or 1)}


def workflows() -> dict[str, str]:
    """Workflow file -> name."""
    return {Path(w["path"]).name: w["name"] for w in http.json_of(get("/actions/workflows", per_page=100))["workflows"]}


def runs(workflow_file: str, count: int = 10) -> list[dict]:
    data = http.json_of(get(f"/actions/workflows/{workflow_file}/runs", per_page=min(count, 100)))
    return [brief(r) for r in data.get("workflow_runs", [])]


def run(run_id: int) -> dict:
    r = http.json_of(get(f"/actions/runs/{run_id}"))
    return {**brief(r), "workflow_file": Path(r.get("path") or "").name}


def jobs(run_id: int) -> list[dict]:
    return http.json_of(get(f"/actions/runs/{run_id}/jobs")).get("jobs", [])


def dispatch(workflow_file: str, inputs: dict, ref: str = "main") -> None:
    """Start a workflow (workflow_dispatch). Needs a token with Actions: write on the repo: agent-watch.yml's
    GITHUB_TOKEN and edots-py serve's GH_TOKEN can, an agent-chat run's GITHUB_TOKEN cannot."""
    if not token():
        raise RuntimeError("no GitHub token (GITHUB_TOKEN / GH_TOKEN) to start a workflow")
    r = http.post(f"{api()}/actions/workflows/{workflow_file}/dispatches", timeout=60,
                      headers={"Accept": "application/vnd.github+json", "Authorization": f"Bearer {token()}"},
                      json={"ref": ref, "inputs": {k: str(v) for k, v in inputs.items()}})
    if r.status_code != 204:
        raise RuntimeError(f"GitHub said {r.status_code}: {r.text[:200]}")


def rerun_failed(run_id: int) -> None:
    """Run the failed jobs of a finished run again (same run id, next attempt). Needs a token with
    Actions: write (agent-watch.yml grants it to its GITHUB_TOKEN)."""
    if not token():
        raise RuntimeError("no GitHub token (GITHUB_TOKEN / GH_TOKEN) to rerun a workflow")
    r = http.post(f"{api()}/actions/runs/{run_id}/rerun-failed-jobs", timeout=60,
                      headers={"Accept": "application/vnd.github+json", "Authorization": f"Bearer {token()}"})
    if r.status_code != 201:
        raise RuntimeError(f"GitHub said {r.status_code}: {r.text[:200]}")


def _artifact_dir(name: str, index: int) -> str:
    """A folder name for an artifact: its own name when it is a plain one, else its place in the list."""
    return name if re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,120}", name or "") else f"artifact-{index + 1}"


def output(run_id: int) -> Path | None:
    """The run's decrypted output (run.log + files), kept in output/agent/run-output/<id>/; None when the run kept
    no encrypted output. A run with one artifact: that artifact's output/ folder. A run with several (flipkart-price
    parts, myntra-history, agent-watch's two jobs): a folder with one subfolder per artifact, named as the artifact,
    so no artifact is left out or mixed with another. Each artifact is downloaded once; the whole run is cached once
    the run has finished."""
    base = config.get().output / "agent" / "run-output"
    dest, done = base / str(run_id), base / f"{run_id}.done"
    if done.is_file():
        names = [n for n in done.read_text(encoding="utf-8").split("\n") if n]
        return (dest / names[0] if len(names) == 1 else dest) if names else None
    arts = http.json_of(get(f"/actions/runs/{run_id}/artifacts", per_page=100)).get("artifacts", [])
    key = env("ARTIFACT_KEY")
    names: list[str] = []
    for index, art in enumerate(arts):
        name = _artifact_dir(str(art.get("name") or ""), index)
        if not (dest / name).is_dir():
            if not key:
                raise RuntimeError("ARTIFACT_KEY not set: the run's output cannot be read")
            blob = get(art["archive_download_url"]).content
            with zipfile.ZipFile(io.BytesIO(blob)) as z:
                member = next((n for n in z.namelist() if n.endswith("output.tar.gz.enc")), None)
                if not member:
                    continue                          # an artifact that is not a run's encrypted output
                data = decrypt(z.read(member), key)
            tmp = dest / f".{name}.part"
            shutil.rmtree(tmp, ignore_errors=True)
            tmp.mkdir(parents=True)
            with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
                tar.extractall(tmp, filter="data")
            (tmp / "output" if (tmp / "output").is_dir() else tmp).rename(dest / name)
            shutil.rmtree(tmp, ignore_errors=True)
        names.append(name)
    if names and run(run_id).get("status") == "completed":
        done.write_text("\n".join(names), encoding="utf-8")
    if not names:
        return None
    return dest / names[0] if len(names) == 1 else dest
