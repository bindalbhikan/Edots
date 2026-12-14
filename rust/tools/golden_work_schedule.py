"""The work schedule's marks on a made-up run history: its shadow bundle as the golden answer
(rust/fixtures/golden/work_schedule.json).

`work_schedule.pipeline.build` writes the November and December 2026 sheets as on 16 Dec 2026 at 10:30 AM IST, with
the app schedule's history stubbed (a task moved, switched off and back on, a change for one day of the month, two
changes at the same moment told apart by their revision) and made-up successful GitHub runs (each workflow begins on
a day of its own, misses a few days and runs a few minutes late; one run comes more than SLOT_HOURS late). Nothing
goes on the network and the clock is fixed. The Rust test (crates/ultron-sales/tests/parity.rs) reruns the marks on
the bundle and must find no difference.
"""
from __future__ import annotations

import json
import os
import tempfile
from dataclasses import replace
from datetime import date, datetime, time, timedelta
from pathlib import Path

NOW = datetime(2026, 12, 16, 10, 30)
MONTHS = [date(2026, 11, 1), date(2026, 12, 1)]


def seed(text: str) -> int:
    return sum(ord(c) * (i + 1) for i, c in enumerate(text))


def changes() -> dict[str, tuple[dict, ...]]:
    """Task name -> its app schedule history (as live_tasks builds it from the dashboard)."""
    def c(origin, target, enabled, at, revision, day=0):
        return {"origin": origin, "target": target, "enabled": enabled, "day": day, "revision": revision, "at": at}
    return {
        "Stock update": (c(600, 620, True, datetime(2026, 12, 5, 12), 1), c(600, 620, False, datetime(2026, 12, 10, 9), 2),
                         c(600, 600, True, datetime(2026, 12, 12, 8), 3)),
        "Monthly MIS": (c(660, 700, True, datetime(2026, 11, 20, 18), 1, day=2),),
        "Login check": (c(480, 490, True, datetime(2026, 12, 1, 7), 5), c(480, 470, True, datetime(2026, 12, 1, 7), 4)),
    }


def runs_of(tasks, workflow: str, since: date) -> list[datetime]:
    """Made-up successful runs of one workflow from `since` up to NOW."""
    s = seed(workflow)
    first = date(2026, 10, 25) + timedelta(days=s % 30)
    out = set()
    d = max(since, first)
    while d <= NOW.date():
        if (d.toordinal() + s) % 9 != 0:   # a missed day now and then
            for t in tasks:
                if t.workflow == workflow and t.due(d):
                    for m in t.slots_on(d):
                        late = 3 + (d.day + m + s) % 7
                        if (d.toordinal() + m + s) % 23 == 0:
                            late = 13 * 60   # past SLOT_HOURS: not counted for the slot
                        at = datetime.combine(d, time()) + timedelta(minutes=m + late)
                        if at <= NOW:
                            out.add(at)
        d += timedelta(days=1)
    return sorted(out)


def run() -> dict:
    from ultron.workings.core import rust_shadow
    from ultron.workings.work_schedule import pipeline as p

    class FixedNow(datetime):
        @classmethod
        def now(cls, tz=None):
            return NOW.replace(tzinfo=p.IST).astimezone(tz) if tz else NOW

    saved = os.environ.get("RUST_SHADOW")
    undo = {name: getattr(p, name) for name in ("datetime", "live_tasks", "github", "successful_runs")}
    undo_out = rust_shadow.output_dir
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        os.environ["RUST_SHADOW"] = "1"
        rust_shadow.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        history = changes()
        tasks = [replace(t, changes=history.get(t.name, ())) for t in p.BASE_TASKS]
        p.datetime = FixedNow
        p.live_tasks = lambda: tasks
        p.github = lambda: ("made-up/repo", None)
        p.successful_runs = lambda workflow, since, repo, s: runs_of(tasks, workflow, since)
        try:
            rust_shadow.start("work-schedule")
            p.build(out / "schedule.xlsx", MONTHS, NOW)
            return json.loads((out / "shadow" / "work-schedule" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            for name, value in undo.items():
                setattr(p, name, value)
            p.TASKS = list(p.BASE_TASKS)
            rust_shadow.output_dir = undo_out
            if saved is None:
                os.environ.pop("RUST_SHADOW", None)
            else:
                os.environ["RUST_SHADOW"] = saved


if __name__ == "__main__":
    print(json.dumps(run(), indent=1)[:3000])
