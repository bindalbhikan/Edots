"""The chat agent always answers within its time budget (bug report #25): once the wall-clock budget is spent, the
model gives its answer from what it has, and if even that cannot come in time, an "out of time" answer is sent."""
from pathlib import Path

import pytest

from edots.core import llm

yaml = pytest.importorskip("yaml")


class Clock:
    def __init__(self):
        self.now = 1000.0

    def __call__(self):
        return self.now


def _answer(calls, tool_call=True):
    msg = {"content": "partial"}
    if tool_call:
        msg["tool_calls"] = [{"id": "1", "function": {"name": "slow", "arguments": "{}"}}]
    return {"model": "x:y", "choices": [{"message": msg}], "usage": {}}


def test_the_budget_ends_the_tool_steps_and_asks_for_the_answer(monkeypatch):
    clock, seen = Clock(), []
    monkeypatch.setattr(llm.time, "monotonic", clock)

    def chat(messages, tools=(), model="", max_tokens=4000, tier="", deadline=0.0):
        seen.append((bool(tools), deadline))
        return _answer(seen) if tools else {"model": "x:y", "choices": [{"message": {"content": "What I found so far"}}]}

    @llm.tool
    def slow() -> str:
        """A tool that takes ten minutes."""
        clock.now += 600
        return "done"
    monkeypatch.setattr(llm, "chat", chat)
    text, usage = llm.agent_loop("sys", "q", [slow], max_steps=12, budget=540)
    assert text == "What I found so far"
    assert [t for t, _ in seen] == [True, False]              # one tool step, then the answer with no tools
    assert all(d > 1000 for _, d in seen) and usage["timed_out"]


def test_out_of_time_is_still_an_answer(monkeypatch):
    clock = Clock()
    monkeypatch.setattr(llm.time, "monotonic", clock)

    def chat(messages, tools=(), model="", max_tokens=4000, tier="", deadline=0.0):
        clock.now += 700
        if not tools:
            raise llm.LLMError("every model failed: out of time")
        return _answer([])
    monkeypatch.setattr(llm, "chat", chat)
    text, usage = llm.agent_loop("sys", "q", [], max_steps=12, budget=540)
    assert "ran out of time" in text.lower() and usage["timed_out"]


def test_a_model_failure_before_the_budget_is_still_an_error(monkeypatch):
    def chat(*a, **k):
        raise llm.LLMError("no model")
    monkeypatch.setattr(llm, "chat", chat)
    with pytest.raises(llm.LLMError):
        llm.agent_loop("sys", "q", [], budget=540)


def test_chat_stops_trying_models_past_its_deadline(monkeypatch):
    clock = Clock()
    monkeypatch.setattr(llm.time, "monotonic", clock)
    tried = []

    class Slow:
        def __init__(self):
            self.chat = self.completions = self

        def create(self, **body):
            tried.append(body["timeout"])
            clock.now += 100
            raise llm_timeout()
    import httpx
    import openai

    def llm_timeout():
        return openai.APITimeoutError(request=httpx.Request("POST", "https://x"))
    monkeypatch.setattr(llm, "choices", lambda tier="": [llm.models.Choice(p, "m", "env") for p in ("a", "b", "c")])
    monkeypatch.setattr(llm, "client", lambda p, k="": Slow())
    with pytest.raises(llm.LLMError, match="out of time"):
        llm.chat([{"role": "user", "content": "x"}], deadline=1150)
    assert tried == [150, 50]                                  # each try within what is left; the third not tried


def test_the_chat_workflow_stops_the_bot_before_the_job_limit():
    wf = yaml.safe_load((Path(__file__).resolve().parents[1] / ".github/workflows/agent-chat.yml").read_text())
    job = wf["jobs"]["run"]
    minutes = int(job["env"]["RUN_TIMEOUT"].rstrip("m"))
    assert minutes + 4 <= job["timeout-minutes"]               # setup + encrypting the log fit after it


def _empty_then(texts, seen):
    def chat(messages, tools=(), model="", max_tokens=4000, tier="", deadline=0.0):
        seen.append((bool(tools), messages[-1]["content"]))
        return {"model": "x:y", "choices": [{"message": {"content": texts[len(seen) - 1]}}]}
    return chat


@pytest.mark.parametrize("max_steps", [8, 0])          # in the middle of the steps, and at the very last one
def test_an_empty_answer_is_asked_for_once_more(monkeypatch, max_steps):
    seen = []
    monkeypatch.setattr(llm, "chat", _empty_then([" ", "The sale report is on its way"], seen))
    text, _ = llm.agent_loop("sys", "sale report", [], max_steps=max_steps)
    assert text == "The sale report is on its way"
    assert len(seen) == 2 and not seen[1][0] and "empty" in seen[1][1]


def test_a_second_empty_answer_ends_it(monkeypatch):
    seen = []
    monkeypatch.setattr(llm, "chat", _empty_then(["", None], seen))
    assert llm.agent_loop("sys", "q", [])[0] == "" and len(seen) == 2
