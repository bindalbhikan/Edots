"""Runs one command and writes what it cost: wall time, CPU time, waiting time and peak memory.

    python scripts/github/measure_run.py <result file> <command> [args ...]

Used by scripts/github/ci_run.sh around `python run.py <bot>` (phase 0 of the Rust plan, rust/docs/phase-0.md).
The result is one line of plain numbers (no data of the run), so ci_run.sh prints it in the public log:

    measure: wall 615.0 s · cpu 12.4 s (user 10.9, sys 1.5) · waiting 602.6 s (98%) · peak memory 412 MB

"waiting" is wall time minus CPU time: network, portal and sleep time. CPU and peak memory count every process the
command started and waited for (the bot, LibreOffice, ...). The command's own exit code is returned unchanged, and a
signal sent to this wrapper (a cancelled job) is passed on to the command, so the bot stops the same way as before.

The office PC's runner is Windows (Myntra zero TD, grouping), which has no `resource` module and no SIGHUP: there the
line has the wall time only. Measuring never stops the command from running.
"""
from __future__ import annotations

import shutil
import signal
import subprocess
import sys
import time

try:
    import resource
except ImportError:            # Windows
    resource = None


def main() -> int:
    if len(sys.argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    result, cmd = sys.argv[1], sys.argv[2:]
    # the command PATH names, as the shell finds it: Windows looks beside the running python.exe first, which for a
    # venv is the base Python, without Ultron
    cmd[0] = shutil.which(cmd[0]) or cmd[0]
    start = time.monotonic()
    child = subprocess.Popen(cmd)

    def forward(signum, _frame):
        try:
            child.send_signal(signum)
        except ProcessLookupError:
            pass
        except ValueError:         # Windows passes on no signal but SIGTERM
            child.terminate()

    for name in ("SIGINT", "SIGTERM", "SIGHUP"):
        if hasattr(signal, name):
            signal.signal(getattr(signal, name), forward)
    while True:
        try:
            code = child.wait()
            break
        except InterruptedError:
            continue
    wall = time.monotonic() - start
    line = f"measure: wall {wall:.1f} s"
    if resource is not None:
        use = resource.getrusage(resource.RUSAGE_CHILDREN)
        cpu = use.ru_utime + use.ru_stime
        waiting = max(wall - cpu, 0.0)
        share = 100 * waiting / wall if wall > 0 else 0.0
        peak_mb = use.ru_maxrss / 1024  # Linux reports KB
        line += (f" · cpu {cpu:.1f} s (user {use.ru_utime:.1f}, sys {use.ru_stime:.1f}) · "
                 f"waiting {waiting:.1f} s ({share:.0f}%) · peak memory {peak_mb:.0f} MB")
    try:
        with open(result, "w", encoding="utf-8") as f:
            f.write(line + "\n")
    except OSError:
        pass
    # a command killed by a signal gives a negative code; the shell's way is 128 + signal
    return code if code >= 0 else 128 - code


if __name__ == "__main__":
    sys.exit(main())
