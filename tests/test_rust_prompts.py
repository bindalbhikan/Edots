"""The Rust runs ask the model with the same prompts as the Python pipelines (rust/crates/ultron-cli/src/prompts.rs)."""
import json
from pathlib import Path

from ultron.workings.ajio_spf.followup import PROMPT as AJIO_SPF_REPLY
from ultron.workings.ajio_tat.pipeline import SCORE_COMMENT as AJIO_SCORE
from ultron.workings.deadstock.pipeline import COMMENT as DEADSTOCK
from ultron.workings.evening.pipeline import COMMENT as EVENING
from ultron.workings.mis.pipeline import PLAN as MIS
from ultron.workings.morning.pipeline import COMMENT as MORNING
from ultron.workings.weekly.pipeline import COMMENT as WEEKLY

PROMPTS = Path(__file__).resolve().parents[1] / "rust" / "crates" / "ultron-cli" / "src" / "prompts.rs"


def test_prompts_match_python():
    text = PROMPTS.read_text(encoding="utf-8")
    for name, prompt in (("WEEKLY", WEEKLY), ("MIS", MIS), ("DEADSTOCK", DEADSTOCK), ("EVENING", EVENING),
                         ("MORNING", MORNING), ("AJIO_SCORE", AJIO_SCORE), ("AJIO_SPF_REPLY", AJIO_SPF_REPLY)):
        assert f"pub const {name}: &str = {json.dumps(prompt, ensure_ascii=False)};" in text, name
