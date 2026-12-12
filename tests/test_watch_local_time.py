"""agents/watch.py: the model is told when the run started in the owner's local time, not UTC (Low list)."""
from ultron.agents import watch


def test_the_watcher_tells_the_model_the_local_start_time(monkeypatch):
    seen = {}

    def loop(system, task, tools, max_steps=0):
        seen["task"] = task
        return "STATUS: OK", {}
    monkeypatch.setattr(watch.llm, "agent_loop", loop)
    monkeypatch.setattr(watch, "past", lambda wf, errors: "")
    info = {"id": 9, "workflow": "W", "workflow_file": "vms.yml", "conclusion": "success", "minutes": 3.0,
            "started": "2026-12-12T04:00:00Z", "started_local": "2026-12-12 09:30 +0530", "event": "schedule",
            "commit": "abc"}
    watch.check(info, [], ["slow"], "", "")
    assert "started 2026-12-12 09:30 +0530" in seen["task"] and "04:00:00Z" not in seen["task"]
