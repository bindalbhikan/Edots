"""integrations/github.py output(): a run with several artifacts (flipkart-price parts, myntra-history, agent-watch's
two jobs) is read whole, each artifact in a folder of its own, never only the first one listed (bug report #23)."""
import io
import tarfile
import zipfile

import pytest

from ultron.integrations import github


def _artifact(files: dict[str, bytes]) -> bytes:
    """A GitHub artifact zip holding secure/output.tar.gz.enc ("encrypted" as is: decrypt is stubbed)."""
    tar_bytes = io.BytesIO()
    with tarfile.open(fileobj=tar_bytes, mode="w:gz") as tar:
        for name, data in files.items():
            info = tarfile.TarInfo(f"output/{name}")
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    blob = io.BytesIO()
    with zipfile.ZipFile(blob, "w") as z:
        z.writestr("output.tar.gz.enc", tar_bytes.getvalue())
    return blob.getvalue()


class _Resp:
    def __init__(self, content=b"", data=None):
        self.content, self.data = content, data


@pytest.fixture()
def fake_run(monkeypatch, tmp_path):
    monkeypatch.setenv("ARTIFACT_KEY", "k")
    monkeypatch.setattr(github, "decrypt", lambda blob, key: blob)
    zips = {"part-1": _artifact({"run.log": b"part one log\n", "p1.csv": b"a\n"}),
            "part-2": _artifact({"run.log": b"part two log\n", "p2.csv": b"b\n"})}
    calls = []

    def get(path, **params):
        calls.append(path)
        if path.endswith("/artifacts"):
            return _Resp(data={"artifacts": [{"name": n, "archive_download_url": f"https://x/{n}"} for n in zips]})
        return _Resp(content=zips[path.rsplit("/", 1)[1]])

    monkeypatch.setattr(github, "get", get)
    monkeypatch.setattr(github.http, "json_of", lambda r: r.data)
    monkeypatch.setattr(github, "run", lambda run_id: {"status": "completed"})
    return zips, calls


def test_every_artifact_is_read_each_in_its_own_folder(fake_run):
    zips, calls = fake_run
    root = github.output(7)
    assert (root / "part-1" / "run.log").read_text() == "part one log\n"
    assert (root / "part-2" / "run.log").read_text() == "part two log\n"
    assert (root / "part-2" / "p2.csv").is_file()
    downloads = [c for c in calls if not c.endswith("/artifacts")]
    assert sorted(downloads) == ["https://x/part-1", "https://x/part-2"]
    calls.clear()
    assert github.output(7) == root and calls == []          # cached: nothing downloaded again


def test_one_artifact_keeps_the_plain_paths(fake_run):
    zips, _ = fake_run
    del zips["part-2"]
    root = github.output(8)
    assert (root / "run.log").read_text() == "part one log\n" and (root / "p1.csv").is_file()


def test_run_log_reads_every_artifacts_log(fake_run):
    from ultron.tools import runs
    text = runs.run_log(9)
    assert "===== part-1/run.log =====" in text and "part one log" in text and "part two log" in text
    assert "part two log" in runs.run_log(9, grep="two")
