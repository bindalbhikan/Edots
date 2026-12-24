"""Generate from the code what other parts need of it:

* worker/actions.json                  the shared action registry, from agent.toml and the workflows' input declarations
* scripts/github/push_triggers.json    the workflows a push to main starts and their path filters, for change_live.py: GitHub
                                       starts none of them when a workflow's own token merges
* worker/settings.json                 GitHub's secrets and variables for the dashboard (worker/github.js): the words of
                                       .env.example, and which working uses which name
"""
from __future__ import annotations

import json
import re
import sys
import tomllib
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
Loader = getattr(yaml, "CSafeLoader", yaml.SafeLoader)


def triggers(path: Path) -> dict:
    workflow = yaml.load(path.read_text(encoding="utf-8"), Loader=Loader)
    on = workflow.get("on", workflow.get(True, {})) or {}
    return on if isinstance(on, dict) else {name: None for name in ([on] if isinstance(on, str) else on)}


def push_triggers() -> dict[str, list[str]]:
    """{workflow file: its path filters, [] = every push}, of the workflows that run on a push to main and by hand."""
    out = {}
    for path in sorted((ROOT / ".github/workflows").glob("*.yml")):
        on = triggers(path)
        push = on.get("push") or {}
        if "push" not in on or "main" not in push.get("branches", ["main"]):
            continue
        if "workflow_dispatch" not in on:
            raise ValueError(f"{path.name}: runs on a push to main but has no workflow_dispatch, so a change made live on the "
                             "dashboard could not start it")
        out[path.name] = list(push.get("paths", []))
    return out


def build() -> dict:
    actions = tomllib.loads((ROOT / "agent.toml").read_text(encoding="utf-8"))["actions"]
    for name, action in actions.items():
        definition = triggers(ROOT / ".github/workflows" / action["workflow"]).get("workflow_dispatch") or {}
        declared = definition.get("inputs", {}) or {}
        unknown = set(action.get("inputs", [])) - set(declared)
        if unknown:
            raise ValueError(f"{name}: undeclared workflow inputs {sorted(unknown)}")
        action["chat"] = "chat_id" in declared
        action["fields"] = {key: {"description": str(declared[key].get("description", key)),
                                   "default": str(declared[key].get("default", "")),
                                   "type": declared[key].get("type", "string"),
                                   **({"options": declared[key]["options"]} if "options" in declared[key] else {})}
                            for key in action.get("inputs", [])}
    return actions


def explained(text: str) -> list[dict]:
    """The names of .env.example in their groups, with the words written for the dashboard (its top says how)."""
    groups, words = [], {}
    for line in text.splitlines():
        if title := re.fullmatch(r"# ---- (.+)", line):
            groups.append({"title": title[1].strip(), "names": []})
            words = {}
        elif line[:2] in ("#:", "#!", "#="):
            if line[:2] == "#:":
                words = {}
            key = {"#:": "about", "#!": "also", "#=": "choices"}[line[:2]]
            words[key] = line[2:].strip() if key != "choices" else [
                dict(zip(("value", "label"), (part.strip() for part in choice.split(" = ", 1)))) for choice in line[2:].split("|")]
        elif groups and (name := re.fullmatch(r"(?:# )?([A-Z][A-Z0-9_]+)=(\S*)(?:   .*)?", line)):
            groups[-1]["names"].append({"name": name[1], **words, "usual": name[2]})
    return groups


def settings() -> dict:
    """{workings: [name], groups: [{title, names: [{name, secret, about, also?, choices?, usual?, used: [index of workings]}]}]}."""
    workings, used, secret, fallback = [], {}, set(), {}
    for path in sorted((ROOT / ".github/workflows").glob("*.yml")):
        text = path.read_text(encoding="utf-8")
        found = set(re.findall(r"\b(secrets|vars)\.([A-Z][A-Z0-9_]+)", text)) - {("secrets", "GITHUB_TOKEN")}
        if found:
            workings.append(re.search(r"^name:\s*(.+)$", text, re.M)[1].strip().strip('"'))
        for kind, name in found:
            used.setdefault(name, set()).add(len(workings) - 1)
            if kind == "secrets":
                secret.add(name)
        fallback |= dict(re.findall(r"vars\.([A-Z][A-Z0-9_]+) \|\| '([^']*)'", text))
    groups, told = [], set()
    for group in explained((ROOT / ".env.example").read_text(encoding="utf-8")):
        names = []
        for n in group["names"]:
            name, choices = n["name"], n.get("choices")
            if name not in used:                    # only for a run on a PC
                continue
            if "about" not in n:
                raise ValueError(f"{name}: a workflow uses it, but .env.example has no words for it (#: ...)")
            if name in told:
                raise ValueError(f"{name}: twice in .env.example")
            told.add(name)
            usual = fallback.get(name) or n["usual"] or (choices[0]["value"] if choices else "")
            if choices and usual not in [c["value"] for c in choices]:
                raise ValueError(f"{name}: its usual value {usual!r} is none of its choices in .env.example")
            names.append({**{k: v for k, v in n.items() if k != "usual"}, "secret": name in secret,
                          **({"usual": usual} if usual and name not in secret else {}), "used": sorted(used[name])})
        if names:
            groups.append({"title": group["title"], "names": names})
    if missing := sorted(set(used) - told):
        raise ValueError(f"used by a workflow, but not in .env.example: {', '.join(missing)}")
    return {"workings": workings, "groups": groups}


def generated() -> dict[Path, str]:
    """{file: its content}; sync_docs.py writes them too."""
    return {ROOT / name: json.dumps(value, indent=2, ensure_ascii=False) + "\n"
            for name, value in (("worker/actions.json", build()), ("scripts/github/push_triggers.json", push_triggers()),
                                ("worker/settings.json", settings()))}


def main() -> int:
    stale = False
    for target, content in generated().items():
        if "--check" not in sys.argv:
            target.write_text(content, encoding="utf-8", newline="\n")
        elif not target.exists() or target.read_text(encoding="utf-8") != content:
            print(f"Run python scripts/docs/sync_controls.py; {target.relative_to(ROOT).as_posix()} is stale.")
            stale = True
    return int(stale)


if __name__ == "__main__":
    raise SystemExit(main())
