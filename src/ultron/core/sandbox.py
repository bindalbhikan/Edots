"""Runs a script the agent wrote, in a locked container, for a dynamic (ad-hoc) working.

The script gets only what the trusted caller copied in, and nothing else of the machine it runs on:

    /data   the input files, read-only
    /out    where it writes its results (xlsx, csv, png, txt), the only place it can write
    /tmp    scratch space in memory

No network, no secrets (the container starts with an empty environment), no other files of the host, an
unprivileged user, every Linux capability dropped, and limits on time, memory, CPU and processes. It runs the
host's own Python read-only (sys.base_prefix / sys.prefix mounted at the same paths), so it has exactly the
libraries of uv.lock: Polars, fastexcel / python-calamine, xlsxwriter, Pillow.

Needs Docker on Linux (GitHub's ubuntu runner has it). The container's base image is ULTRON_SANDBOX_IMAGE,
default ubuntu:24.04 (the runner's own system, so the mounted Python finds the same C library).

What a script can write is bounded while it runs, not only afterwards: its printed output is read as it comes and
only the end is kept (never all of it in memory), each file is capped by RLIMIT_FSIZE, and /out is measured every
half second: over OUT_MAX_BYTES or OUT_MAX_FILES the container is stopped and its results dropped.
"""
from __future__ import annotations

import logging
import os
import shutil
import subprocess
import sys
import threading
import time
import uuid
from dataclasses import dataclass, field
from pathlib import Path

from .config import env

log = logging.getLogger("ultron")

TIMEOUT = 240                 # seconds one script may run
OUTPUT_CHARS = 6000           # of its printed output, given back to the model
OUT_MAX_BYTES = 60 * 1024 * 1024
OUT_MAX_FILES = 500           # result files of one script
KEEP_BYTES = 64 * 1024        # of its printed output kept while it runs (the end); the model gets OUTPUT_CHARS of it
POLL = 0.5                    # seconds between two looks at /out
DEFAULT_IMAGE = "ubuntu:24.04"


@dataclass
class Result:
    code: int
    output: str
    files: list[Path] = field(default_factory=list)
    timed_out: bool = False


def image() -> str:
    return env("ULTRON_SANDBOX_IMAGE") or DEFAULT_IMAGE


def unavailable() -> str:
    """Why scripts cannot run on this machine; empty when they can."""
    if not sys.platform.startswith("linux"):
        return "dynamic workings run on GitHub's Linux runner only (this machine is not Linux)"
    if not shutil.which("docker"):
        return "Docker is not installed on this machine"
    try:
        r = subprocess.run(["docker", "info", "--format", "{{.ServerVersion}}"], capture_output=True,
                           text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return f"Docker does not answer: {exc}"
    return "" if r.returncode == 0 else f"Docker does not answer: {r.stderr.strip()[:200]}"


def _python_paths() -> list[Path]:
    """The host folders that hold this Python and its libraries (mounted read-only at the same paths)."""
    paths = {Path(sys.base_prefix).resolve(), Path(sys.prefix).resolve()}
    exe = Path(sys.executable).resolve()
    if not any(exe.is_relative_to(p) for p in paths):
        paths.add(exe.parent.parent)
    return sorted(paths)


def _mounts() -> list[str]:
    out = []
    for p in _python_paths():
        out += ["-v", f"{p}:{p}:ro"]
    return out


def _library_path() -> list[str]:
    """LD_LIBRARY_PATH for the script, when the host has one: only the folders inside the mounted Python.

    actions/setup-python builds a shared libpython and points LD_LIBRARY_PATH at it, and the container starts
    with an empty environment, so without this the interpreter could fail to load. Folders outside the mounted
    Python are dropped (they do not exist in the container); the value holds paths only, never a secret.
    """
    roots = _python_paths()
    keep = []
    for part in os.environ.get("LD_LIBRARY_PATH", "").split(":"):
        if not part.strip():
            continue
        path = Path(part).resolve()
        if any(path.is_relative_to(r) for r in roots) and str(path) not in keep:
            keep.append(str(path))
    return ["--env", f"LD_LIBRARY_PATH={':'.join(keep)}"] if keep else []


def command(name: str, job: Path, data: Path, out: Path) -> list[str]:
    """The docker run line (kept separate so tests can check every limit is on it)."""
    return ["docker", "run", "--rm", "--name", name,
            "--network", "none", "--read-only", "--tmpfs", "/tmp:rw,size=512m",
            "--user", "65534:65534", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
            "--pids-limit", "256", "--memory", "3g", "--cpus", "2", "--ulimit", f"fsize={OUT_MAX_BYTES}",
            "--env", "HOME=/tmp", "--env", "PYTHONDONTWRITEBYTECODE=1", "--env", "TZ=Asia/Kolkata",
            "--env", "POLARS_MAX_THREADS=2", *_library_path(),
            "-v", f"{job}:/job:ro", "-v", f"{data}:/data:ro", "-v", f"{out}:/out:rw",
            *_mounts(), "--workdir", "/out", image(),
            str(Path(sys.executable)), "-I", "/job/main.py"]


def _ensure_image() -> None:
    if subprocess.run(["docker", "image", "inspect", image()], capture_output=True, timeout=60).returncode:
        pulled = subprocess.run(["docker", "pull", "-q", image()], capture_output=True, text=True, timeout=300)
        if pulled.returncode:
            raise RuntimeError(f"the sandbox image {image()} could not be pulled: {pulled.stderr.strip()[:200]}")


def _out_size(out: Path) -> tuple[int, int]:
    """(bytes, files) under out; files that vanish while counted are skipped."""
    size = count = 0
    for root, _, names in os.walk(out):
        for n in names:
            try:
                size += os.lstat(os.path.join(root, n)).st_size
            except OSError:
                continue
            count += 1
    return size, count


def _stop(name: str, proc: subprocess.Popen) -> None:
    try:
        subprocess.run(["docker", "kill", name], capture_output=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired):
        pass
    proc.kill()


def _watch(cmd: list[str], name: str, out: Path, timeout: int) -> tuple[int, str, bool, str]:
    """Run the container: (exit code, the end of its output, timed out, why it was stopped or "")."""
    proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                            env={"PATH": os.environ.get("PATH", "/usr/bin:/bin")})
    tail, total = bytearray(), [0]
    if proc.stdout is None:  # cannot happen with stdout=PIPE; keeps the type checker honest
        raise RuntimeError("the sandbox's output pipe did not open")
    fd = proc.stdout.fileno()

    def read() -> None:
        while chunk := os.read(fd, 65536):
            total[0] += len(chunk)
            tail.extend(chunk)
            del tail[:-KEEP_BYTES]
    reader = threading.Thread(target=read, daemon=True)
    reader.start()
    started, why, timed_out = time.monotonic(), "", False
    while proc.poll() is None:
        if time.monotonic() - started > timeout:
            timed_out, why = True, f"Stopped: the script ran longer than {timeout} seconds."
        else:
            size, count = _out_size(out)
            if size > OUT_MAX_BYTES or count > OUT_MAX_FILES:
                why = (f"Stopped: its results passed {OUT_MAX_BYTES:,} bytes or {OUT_MAX_FILES} files "
                       f"({size:,} bytes, {count} files): none kept.")
        if why:
            _stop(name, proc)
            break
        time.sleep(POLL)
    code = proc.wait()
    reader.join(timeout=10)
    text = bytes(tail).decode("utf-8", "replace")
    if total[0] > len(tail):
        text = f"({total[0] - len(tail):,} earlier bytes of output not kept) ...\n" + text
    return (124 if timed_out else code), text, timed_out, why


def run(script: str, data: Path, work: Path, timeout: int = TIMEOUT) -> Result:
    """Run `script` with `data` as /data; its results land in work/out. work must be new and empty."""
    reason = unavailable()
    if reason:
        raise RuntimeError(reason)
    job, out = work / "job", work / "out"
    job.mkdir(parents=True, exist_ok=False)
    out.mkdir()
    (job / "main.py").write_text(script, encoding="utf-8")
    for p in (job, job / "main.py", data, *data.rglob("*")):
        p.chmod(0o755 if p.is_dir() else 0o644)
    out.chmod(0o777)          # the container's user (nobody) writes here
    _ensure_image()
    name = f"ultron-adhoc-{uuid.uuid4().hex[:12]}"
    code, text, timed_out, why = _watch(command(name, job, data, out), name, out, timeout)
    if why:
        text += "\n" + why
    files = sorted(p for p in out.rglob("*") if p.is_file())
    total = sum(p.stat().st_size for p in files)
    if (why and not timed_out) or total > OUT_MAX_BYTES or len(files) > OUT_MAX_FILES:
        if not why:
            text += f"\nThe results were {total:,} bytes in {len(files)} files, over {OUT_MAX_BYTES:,} bytes or " \
                    f"{OUT_MAX_FILES} files: none kept."
        shutil.rmtree(out, ignore_errors=True)
        out.mkdir()
        files = []
    if len(text) > OUTPUT_CHARS:
        text = f"({len(text) - OUTPUT_CHARS} earlier characters cut) ...\n" + text[-OUTPUT_CHARS:]
    log.info("Sandbox script ended with %s, %d result files", code, len(files))
    return Result(code, text, files, timed_out)
