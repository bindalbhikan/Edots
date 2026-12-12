"""tools/runs.py run_log: the model's grep is words to find, never a regular expression that can run for hours on a
long log (catastrophic backtracking) (Low list)."""
import time

import pytest

from ultron.integrations import github
from ultron.tools import runs


@pytest.fixture()
def log(tmp_path, monkeypatch):
    out = tmp_path / "output"
    out.mkdir()
    lines = ["a" * 40 + "!" for _ in range(2000)] + ["12:00:01 ERROR Master after merge: 10 rows", "WARNING (x+) late"]
    (out / "run.log").write_text("\n".join(lines) + "\n")
    monkeypatch.setattr(github, "output", lambda run_id: out)
    return out


def test_a_backtracking_pattern_cannot_hang_the_tool(log):
    started = time.monotonic()
    text = runs.run_log(1, grep="(a+)+$")
    assert time.monotonic() - started < 2 and "no line matches" in text


def test_words_and_alternatives_still_match(log):
    assert "Master after merge" in runs.run_log(1, grep="master after merge")
    text = runs.run_log(1, grep="ERROR|warning")
    assert "Master after merge" in text and "(x+) late" in text
    assert "(x+) late" in runs.run_log(1, grep="(x+)")          # regex characters are plain text
