"""Phase 0 of the Rust plan (rust/docs/phase-0.md): what each bot's GitHub run costs, as a Markdown table.

    python scripts/github/run_measures.py --since 2026-12-07            # setup and run time from the Actions API
    python scripts/github/run_measures.py --since 2026-12-15 --logs     # + CPU, waiting and peak memory

Needs the GitHub CLI (`gh`, signed in). Setup time = job start + checkout + ./.github/actions/setup; run time = the
longest other step (the bot). With --logs it also reads each job's public log for the `measure:` line that
scripts/github/measure_run.py prints (runs from 15 Dec 2026 on); the log holds only numbers, no data of the run.
Dev - and Agent - Watch workflows are left out (not bots).
"""
from __future__ import annotations

import argparse
import json
import re
import statistics as st
import subprocess
from collections import defaultdict
from datetime import datetime

REPO = "bindalbhikan/Ultron"
SETUP = {"Set up job", "Run actions/checkout@v4", "Run ./.github/actions/setup"}
SKIP = ("docs-sync.yml", "lint.yml", "tests.yml", "agent-watch.yml", "cloudflare-deploy.yml", "branch-cleanup.yml")
MEASURE = re.compile(r"measure: wall ([\d.]+) s · cpu ([\d.]+) s .*? · waiting ([\d.]+) s \(\d+%\) · peak memory (\d+) MB")


def gh(path: str, raw: bool = False):
    out = subprocess.run(["gh", "api", path], capture_output=True, text=True, check=True).stdout
    return out if raw else json.loads(out)


def secs(a: str | None, b: str | None) -> float:
    if not a or not b:
        return 0.0
    f = lambda s: datetime.fromisoformat(s.replace("Z", "+00:00"))  # noqa: E731
    return (f(b) - f(a)).total_seconds()


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--since", required=True, help="YYYY-MM-DD (UTC), runs created on or after")
    ap.add_argument("--logs", action="store_true", help="also read the measure: line of each job's log")
    a = ap.parse_args()
    runs, page = [], 1
    while True:
        d = gh(f"repos/{REPO}/actions/runs?per_page=100&page={page}&created=>={a.since}&status=completed")
        runs += d["workflow_runs"]
        if len(d["workflow_runs"]) < 100:
            break
        page += 1
    by = defaultdict(list)
    for r in runs:
        wf = r["path"].split("/")[-1]
        if wf in SKIP or r["conclusion"] not in ("success", "failure"):
            continue
        for j in gh(f"repos/{REPO}/actions/runs/{r['id']}/jobs?per_page=50")["jobs"]:
            steps = {s["name"]: secs(s.get("started_at"), s.get("completed_at")) for s in j.get("steps") or []}
            if "Run ./.github/actions/setup" not in steps:
                continue
            setup = sum(v for k, v in steps.items() if k in SETUP)
            rest = [v for k, v in steps.items() if k not in SETUP and not k.startswith("Post") and k != "Complete job"]
            m = None
            if a.logs:
                try:
                    m = MEASURE.search(gh(f"repos/{REPO}/actions/jobs/{j['id']}/logs", raw=True))
                except subprocess.CalledProcessError:
                    m = None
            by[wf].append((setup, max(rest, default=0.0), m and tuple(float(x) for x in m.groups())))
    print("| Workflow | Runs | Setup (median s) | Run (median min) | Run (max min) | CPU (median s) | Waiting (median %) | Peak memory (max MB) |")
    print("|---|---|---|---|---|---|---|---|")
    for wf, v in sorted(by.items(), key=lambda kv: -sum(x[1] for x in kv[1])):
        ms = [x[2] for x in v if x[2]]
        cpu = f"{st.median(m[1] for m in ms):.0f}" if ms else "-"
        wait = f"{st.median(100 * m[2] / m[0] for m in ms if m[0]):.0f}" if ms else "-"
        mem = f"{max(m[3] for m in ms):.0f}" if ms else "-"
        print(f"| {wf} | {len(v)} | {st.median(x[0] for x in v):.0f} | {st.median(x[1] for x in v) / 60:.1f} | "
              f"{max(x[1] for x in v) / 60:.1f} | {cpu} | {wait} | {mem} |")


if __name__ == "__main__":
    main()
