"""Schedule revisions affect only starts due while that revision was active."""
from datetime import date, datetime

from ultron.workings.work_schedule import pipeline as schedule



def test_report_job_receives_shared_schedule_credentials():
    from pathlib import Path
    import yaml
    path = Path(__file__).resolve().parents[1] / ".github/workflows/agent-watch.yml"
    workflow = yaml.load(path.read_text(encoding="utf-8"), Loader=getattr(yaml, "CSafeLoader", yaml.SafeLoader))
    variables = workflow["jobs"]["schedule"]["env"]
    assert variables["DASHBOARD_URL"] == "${{ secrets.DASHBOARD_URL }}"
    assert variables["DASHBOARD_TOKEN"] == "${{ secrets.DASHBOARD_TOKEN }}"


def change(at, target, enabled=True, *, day=0):
    return {"at": datetime.fromisoformat(at), "origin": 540, "target": target, "enabled": enabled, "day": day}


def test_rescheduling_does_not_rewrite_previous_days_or_already_due_starts():
    task = schedule.Task("Report", "report.yml", (540,), "DAILY",
                         changes=(change("2026-11-25T09:30:00", 600),))
    assert task.slots_on(date(2026, 11, 24)) == (540,)
    assert task.slots_on(date(2026, 11, 25)) == (540, 600)
    assert task.slots_on(date(2026, 11, 26)) == (600,)


def test_pausing_and_resuming_respect_the_original_slot_time():
    task = schedule.Task("Report", "report.yml", (540,), "DAILY", changes=(
        change("2026-11-25T08:00:00", 540, False),
        change("2026-11-26T10:00:00", 540),
    ))
    assert task.slots_on(date(2026, 11, 24)) == (540,)
    assert task.slots_on(date(2026, 11, 25)) == ()
    assert task.slots_on(date(2026, 11, 26)) == ()
    assert task.slots_on(date(2026, 11, 27)) == (540,)


def test_one_monthly_entry_does_not_change_another_day():
    task = schedule.Task("Grouping", "grouping.yml", (540,), "MONTHLY", days=(1, 4),
                         changes=(change("2026-11-24T08:00:00", 600, day=1),))
    assert task.slots_on(date(2026, 12, 1)) == (600,)
    assert task.slots_on(date(2026, 12, 4)) == (540,)
    assert task.slots_on(date(2026, 12, 2)) == ()


def test_a_time_moved_in_the_code_keeps_the_old_time_on_earlier_days():
    task = schedule.Task("Stock-out", "stock.yml", (630,), "DAILY", before=((date(2026, 12, 14), (600,)),))
    assert task.slots_on(date(2026, 12, 13)) == (600,)
    assert task.slots_on(date(2026, 12, 14)) == (630,)


def test_the_moved_10_am_runs_count_on_the_days_before_and_after_the_move():
    """13 Dec 2026: stock-out, ready stock and the failed listing retry moved off 10:00; the days they ran
    at 10:00 must stay done, not turn into missed boxes."""
    names = ("Stock-out alert", "Ready stock orders", "OMSGuru failed listing retry")
    tasks = {t.name: i for i, t in enumerate(schedule.TASKS) if t.name in names}
    runs = {
        "stock.yml": [datetime(2026, 12, 13, 10, 0, 20), datetime(2026, 12, 14, 10, 30, 15)],
        "ready-stock-orders.yml": [datetime(2026, 12, 13, 10, 0, 20), datetime(2026, 12, 14, 10, 1, 10)],
        "inv-retry.yml": [datetime(2026, 12, 13, 10, 0, 20), datetime(2026, 12, 13, 15, 0, 20),
                          datetime(2026, 12, 14, 10, 15, 30), datetime(2026, 12, 14, 15, 0, 25)],
    }
    done = schedule.done_slots(date(2026, 12, 13), date(2026, 12, 14), runs)
    for name, i in tasks.items():
        for day in (date(2026, 12, 13), date(2026, 12, 14)):
            slots = schedule.TASKS[i].slots_on(day)
            assert slots and all((i, day, k) in done for k in range(len(slots))), (name, day)
