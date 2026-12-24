"""The dashboard's list of GitHub secrets and variables (worker/settings.json) comes from .env.example and the workflows."""
import importlib.util
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("sync_controls", ROOT / "scripts/docs/sync_controls.py")
sync = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sync)


def test_every_name_a_workflow_uses_has_its_words_and_the_list_is_in_step():
    made = sync.settings()                                    # raises when a name has no words
    assert json.loads((ROOT / "worker/settings.json").read_text(encoding="utf-8")) == made, "run python scripts/docs/sync_controls.py"
    names = [n for g in made["groups"] for n in g["names"]]
    assert all(n["about"] and n["used"] for n in names)
    # a secret never carries a usual value or choices: its value cannot be read back to show one
    assert not [n["name"] for n in names if n["secret"] and ("usual" in n or "choices" in n)]


def test_the_words_belong_to_the_names_under_them():
    groups = sync.explained("# ---- One\n#: First\n#! Also\nXA=\n# XB=7   minutes\n# a note\n#: Third\n#= 0 = No | 1 = Yes = sure\nXC=\n# ---- Two\nXD=\n")
    assert groups == [{"title": "One", "names": [{"name": "XA", "about": "First", "also": "Also", "usual": ""}, {"name": "XB", "about": "First", "also": "Also", "usual": "7"},
                                                  {"name": "XC", "about": "Third", "choices": [{"value": "0", "label": "No"}, {"value": "1", "label": "Yes = sure"}], "usual": ""}]},
                      {"title": "Two", "names": [{"name": "XD", "usual": ""}]}]
