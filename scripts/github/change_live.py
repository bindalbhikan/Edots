"""Make a pull request live, take it back or throw it away: the dashboard's Changes page (change-live.yml).

    python3 scripts/github/change_live.py --pr 12 --mode live --sha <the commit the owner looked at>
    python3 scripts/github/change_live.py --pr 12 --mode undo        (or drop)

Only the owner's own tap starts it (worker/control.js change.live / undo / drop refuse the chat agent), and it runs main as
it was before the change, never the change itself. Standard library, git and gh only.

* live  the pull request must be this repository's own, open, still at the commit the owner looked at, without a clash and
        with every check passed. Then it is merged into main.
* undo  a pull request that reverts it is made and merged; when newer changes touch the same lines, nothing happens.
* drop  the pull request is closed.

GitHub starts nothing for a push made with a workflow's own token, so what a push to main would start is started here: every
workflow whose `on: push` fits the changed files (push_triggers.json, written by scripts/docs/sync_controls.py), and the
Cloudflare deploy of the parts that changed. A change to a workflow file goes with CHANGE_TOKEN (code-change.yml): GitHub
refuses it to a workflow's own token, and starts the push workflows itself for that one."""
from __future__ import annotations

import argparse
import base64
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
OWN_BRANCHES = ("ai-change/", "ai-fix/", "undo/")
# cloudflare-deploy.yml's targets and the code each is built from (a test compares them with the imports)
DEPLOY = {
    "migrations": ("services/app_api/migrations/",),
    "app-api": ("services/app_api/", "worker/guard.js"),
    "worker": ("worker/",),
    "dashboard": ("dashboard/", "worker/guard.js"),
}


class Refused(Exception):
    """Why it was not done, in words for the owner."""


def run(*cmd: str, env: dict | None = None) -> str:
    done = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", env={**os.environ, **(env or {})})
    if done.returncode:
        raise subprocess.CalledProcessError(done.returncode, cmd[:3], done.stdout, done.stderr)
    return done.stdout


def api(path: str, method: str = "GET", token: str = "", **fields: str):
    args = [x for k, v in fields.items() for x in ("-f", f"{k}={v}")]
    out = run("gh", "api", "-X", method, path, *args, env={"GH_TOKEN": token} if token else None)
    return json.loads(out) if out.strip() else {}


def settled(repo: str, pr: int) -> dict:
    """The pull request, once GitHub knows whether it can be merged: it works that out after every push, in a few seconds,
    and until then refuses the merge."""
    for _ in range(15):
        pull = api(f"repos/{repo}/pulls/{pr}")
        if pull["state"] != "open" or pull.get("mergeable") is not None:
            break
        time.sleep(2)
    return pull


def refusal(pull: dict, checks: list[dict], repo: str, mode: str, sha: str = "") -> str:
    """Why this pull request must not be merged, reverted or closed now; empty when it may."""
    if ((pull["head"].get("repo") or {}).get("full_name")) != repo or pull["base"]["ref"] != "main":
        return "it is not one of this repository's own changes to main"
    if mode == "undo":
        return "" if pull.get("merged") else "only a change that is live can be taken back"
    if pull["state"] != "open":
        return "it was closed already"
    if mode == "drop":
        return ""
    if pull["head"]["sha"] != sha:
        return "it is not the version you looked at any more"
    if pull.get("mergeable") is None:
        return "GitHub has not worked out yet whether it can be merged; try again in a minute"
    if not pull["mergeable"]:
        return "it clashes with newer code"
    if not checks:
        return "its checks have not run"
    if any(c["status"] != "completed" for c in checks):
        return "its checks are still running"
    bad = [c["name"] for c in checks if c["conclusion"] not in ("success", "neutral", "skipped")]
    return f"a check failed: {', '.join(bad)}" if bad else ""


def fits(pattern: str, path: str) -> bool:
    """GitHub's path filter: ** is anything, * anything within one folder."""
    regex = "".join(".*" if p == "**" else "[^/]*" if p == "*" else re.escape(p) for p in re.split(r"(\*\*|\*)", pattern))
    return re.fullmatch(regex, path) is not None


def followers(files: list[str], triggers: dict[str, list[str]]) -> tuple[list[str], list[str]]:
    """(workflows a push of these files to main starts, Cloudflare parts to deploy)."""
    workflows = sorted(w for w, paths in triggers.items() if not paths or any(fits(p, f) for p in paths for f in files))
    shipped = [f for f in files if "/test/" not in f and not f.endswith(".md")]
    targets = [t for t, parts in DEPLOY.items() if any(f.startswith(p) for p in parts for f in shipped)]
    return workflows, targets


def changed_files(repo: str, pr: int) -> list[str]:
    out = run("gh", "api", "--paginate", f"repos/{repo}/pulls/{pr}/files?per_page=100", "--jq", ".[] | .filename, (.previous_filename // empty)")
    return [line for line in out.splitlines() if line]


def token_for(files: list[str]) -> str:
    """CHANGE_TOKEN when a workflow file changes, else empty (the workflow's own token)."""
    if not any(f.startswith(".github/workflows/") for f in files):
        return ""
    if token := os.environ.get("CHANGE_TOKEN", ""):
        return token
    raise Refused("it changes a GitHub workflow file, which needs the CHANGE_TOKEN secret (docs/apps/dashboard.md)")


def start(files: list[str], pushed: bool) -> str:
    """Start what a push to main would have started (`pushed`: GitHub did that itself); what was started, for the message."""
    workflows, targets = followers(files, json.loads((HERE / "push_triggers.json").read_text(encoding="utf-8")))
    for name in [] if pushed else workflows:
        run("gh", "workflow", "run", name, "--ref", "main")
    if targets:
        run("gh", "workflow", "run", "cloudflare-deploy.yml", "--ref", "main", "-f", f"targets={','.join(targets)}")
    return f"Being deployed now: {', '.join(targets)}." if targets else "Nothing to deploy: the next run uses it."


def merge(repo: str, pr: int, sha: str, title: str, token: str) -> None:
    # its own title and text: the branch's commit may say [skip ci], which must not reach main
    done = api(f"repos/{repo}/pulls/{pr}/merge", "PUT", token, merge_method="squash", sha=sha,
               commit_title=f"{title} (#{pr})", commit_message="Made live by the owner on the dashboard.")
    if not done.get("merged"):
        raise Refused(f"GitHub did not merge it: {done.get('message', 'no reason given')}")


def drop_branch(repo: str, branch: str) -> None:
    if branch.startswith(OWN_BRANCHES):
        try:
            api(f"repos/{repo}/git/refs/heads/{branch}", "DELETE")
        except subprocess.CalledProcessError:
            print(f"branch {branch} not removed")       # tidiness only; the change itself is done


def git(*args: str) -> str:
    return run("git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=github-actions[bot]",
               "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com", *args)


def undo(repo: str, pull: dict, token: str) -> None:
    """Revert the change on a branch of its own and merge that."""
    pr, commit, branch = pull["number"], pull["merge_commit_sha"], f"undo/{pull['number']}"
    git("switch", "-q", "-C", branch, "origin/main")
    parents = git("rev-list", "--parents", "-n", "1", commit).split()[1:]
    try:
        git("revert", "--no-edit", *(["-m", "1"] if len(parents) > 1 else []), commit)
        if token:
            git("commit", "--amend", "-q", "-m", f"Undo #{pr} [skip ci]")      # the push alone starts nothing, the merge does
    except subprocess.CalledProcessError as exc:
        raise Refused("newer changes touch the same lines, so it cannot be taken back by itself; ask for a change instead") from exc
    head = git("rev-parse", "HEAD").strip()
    auth = base64.b64encode(f"x-access-token:{token or os.environ['GH_TOKEN']}".encode()).decode()
    print(f"::add-mask::{auth}")
    git("-c", f"http.https://github.com/.extraheader=AUTHORIZATION: basic {auth}", "push", "-q", "--force", "origin", f"HEAD:refs/heads/{branch}")
    title = f"Undo #{pr}: {pull['title']}"[:250]
    open_now = api(f"repos/{repo}/pulls?state=open&head={repo.split('/')[0]}:{branch}")
    made = open_now[0] if open_now else api(f"repos/{repo}/pulls", "POST", title=title, head=branch, base="main",
                                            body=f"The owner took change #{pr} back on the dashboard.")
    if not settled(repo, made["number"]).get("mergeable"):
        raise Refused("GitHub could not merge the way back; try again in a minute")
    merge(repo, made["number"], head, title, token)
    drop_branch(repo, branch)


def work(repo: str, pr: int, mode: str, sha: str) -> str:
    pull = settled(repo, pr)
    if mode == "live" and pull.get("merged"):
        return f"✅ Change #{pr} is live already."
    checks = api(f"repos/{repo}/commits/{pull['head']['sha']}/check-runs?per_page=100")["check_runs"] if mode == "live" else []
    if why := refusal(pull, checks, repo, mode, sha):
        raise Refused(why)
    title = " ".join(pull["title"].split())
    if mode == "drop":
        api(f"repos/{repo}/pulls/{pr}", "PATCH", state="closed")
        drop_branch(repo, pull["head"]["ref"])
        return f"🗑️ Change #{pr} was thrown away: {title}"
    files = changed_files(repo, pr)
    token = token_for(files)
    if mode == "undo":
        undo(repo, pull, token)
        return f"↩️ Change #{pr} was taken back: {title}. {start(files, bool(token))}"
    merge(repo, pr, sha, title, token)
    drop_branch(repo, pull["head"]["ref"])
    return f"✅ Change #{pr} is live: {title}. {start(files, bool(token))}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pr", type=int, required=True)
    parser.add_argument("--mode", choices=("live", "undo", "drop"), required=True)
    parser.add_argument("--sha", default="")
    args = parser.parse_args()
    ok = True
    try:
        said = work(os.environ["GITHUB_REPOSITORY"], args.pr, args.mode, args.sha)
    except Refused as exc:
        ok, said = False, f"❌ Change #{args.pr} was left as it is: {exc}."
    except subprocess.CalledProcessError as exc:
        ok, said = False, f"❌ Change #{args.pr}: GitHub refused a step ({' '.join(exc.cmd)}). See the run."
        print((exc.stderr or "")[-1500:], file=sys.stderr)
    print(said)
    if out := os.environ.get("GITHUB_OUTPUT"):
        with open(out, "a", encoding="utf-8") as f:
            f.write(f"said={' '.join(said.split())[:900]}\n")
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
