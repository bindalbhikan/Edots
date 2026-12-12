"""An app user cannot read a private run (agent-chat: every user's questions and answers; code-change) through any
tool (bug report #20); the owner's Telegram chat still can."""
import pytest

from ultron.integrations import github
from ultron.tools import controls, files, runs


@pytest.fixture()
def run_out(tmp_path, monkeypatch):
    out = tmp_path / "output"
    out.mkdir()
    (out / "run.log").write_text("Q: another user's private question\n")
    monkeypatch.setattr(github, "output", lambda run_id: out)
    monkeypatch.setattr(github, "run", lambda run_id: {"workflow_file": {1: "agent-chat.yml", 2: "code-change.yml",
                                                                         3: "vms.yml"}[run_id]})
    monkeypatch.setattr(github, "runs", lambda wf, count=10: [{"id": 1}])
    return out


def _as(source):
    return controls.actor.set({"source": source, "jobId": "j"} if source == "job" else {"source": source})


@pytest.mark.parametrize("run_id", [1, 2])
def test_app_chat_cannot_read_private_runs(run_out, run_id):
    token = _as("job")
    try:
        for read in (lambda: runs._out(run_id), lambda: files.resolve(f"run:{run_id}/run.log")):
            with pytest.raises(ValueError, match="private"):
                read()
        assert "private" in runs.recent_runs("agent-chat.yml")
        assert (runs._out(3) / "run.log").is_file()                # a bot's run is still readable
    finally:
        controls.actor.reset(token)


def test_owner_chat_still_reads_them(run_out):
    token = _as("telegram")
    try:
        assert "private question" in runs.run_log(1)
        assert files.resolve("run:1/run.log").is_file()
        assert "private" not in runs.recent_runs("agent-chat.yml")
    finally:
        controls.actor.reset(token)
