"""scripts/github/measure_run.py on every runner: on 15 Dec 2026 its Linux-only import stopped every run of the office
PC (Windows) before the bot started."""
import os
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parent.parent / "scripts" / "github" / "measure_run.py"
NO_RESOURCE = ("import runpy, sys, signal; sys.modules['resource'] = None; vars(signal).pop('SIGHUP', None); "
               "sys.argv = sys.argv[1:]; runpy.run_path(sys.argv[0], run_name='__main__')")


@pytest.mark.parametrize("start", [[], ["-c", NO_RESOURCE]], ids=["this system", "as on Windows"])
@pytest.mark.parametrize("code", [0, 3])
def test_runs_the_command_and_keeps_its_exit_code(tmp_path, start, code):
    out = tmp_path / "measure.txt"
    got = subprocess.run([sys.executable, *start, str(SCRIPT), str(out), sys.executable, "-c", f"raise SystemExit({code})"])
    assert got.returncode == code
    assert out.read_text(encoding="utf-8").startswith("measure: wall ")


def test_python_is_the_one_path_names(tmp_path):
    """`python` inside a venv stays the venv's: Windows would start the base Python the venv was made from."""
    env = {**os.environ, "PATH": str(Path(sys.executable).parent) + os.pathsep + os.environ.get("PATH", "")}
    got = subprocess.run([sys.executable, str(SCRIPT), str(tmp_path / "m.txt"), "python", "-c", "import sys; print(sys.prefix)"],
                         env=env, capture_output=True, text=True)
    assert got.returncode == 0 and Path(got.stdout.strip()) == Path(sys.prefix)
