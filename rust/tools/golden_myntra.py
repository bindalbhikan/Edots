"""Write the Python Myntra workings' own answers for the Rust shadow tests (rust/fixtures/golden/myntra/*.json).

    python rust/tools/golden_myntra.py          (from the repo root or rust/, with Ultron installed)

Each case runs the production Python working (its real `run`, with MYNTRA_SHADOW on) on made-up portal answers and
files: nothing goes on the network, nothing is sent. The bundle the run records is the golden file; the Rust test
(crates/ultron-myntra/tests/golden.rs) runs the Rust port on its inputs and must give the same answers. CI
(.github/workflows/rust.yml) runs this again and fails when a file changes: Python changed, so the port must follow.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
from argparse import Namespace
from pathlib import Path

RUST = Path(__file__).resolve().parents[1]
OUT = RUST / "fixtures" / "golden" / "myntra"
sys.path.insert(0, str(RUST.parent / "src"))


def capture(bot: str, call) -> dict:
    """Run `call()` with the shadow recorder on; the bundle it saved."""
    with tempfile.TemporaryDirectory() as tmp:
        old = {k: os.environ.get(k) for k in ("MYNTRA_SHADOW", "ULTRON_OUTPUT")}
        os.environ.update(MYNTRA_SHADOW="1", ULTRON_OUTPUT=tmp)
        try:
            call()
        finally:
            for k, v in old.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v
        path = Path(tmp) / "shadow" / bot / "bundle.json"
        return json.loads(path.read_text(encoding="utf-8"))


class Patch:
    """Set attributes for one case and put them back after."""

    def __init__(self):
        self.undo = []

    def __call__(self, obj, name, value):
        self.undo.append((obj, name, getattr(obj, name)))
        setattr(obj, name, value)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        for obj, name, value in reversed(self.undo):
            setattr(obj, name, value)


def quiet(*_a, **_k):
    return None


# ---------------------------------------------------------------------------------------------------- myntra-payment

def payment() -> list[dict]:
    from ultron.workings.core import clients, dashboard, telegram
    from ultron.workings.myntra_payment import pipeline as m

    payouts = {
        "MAIN": [
            {"paymentDate": "2026-11-03", "utrNumber": "UTR1", "paymentMethod": "PREPAID", "amount": 125000.5},
            {"paymentDate": "2026-11-03 10:15:00", "utrNumber": "UTR1", "paymentMethod": "prepaid", "amount": 125100.25},
            {"paymentDate": "2026-11-17", "utrNumber": "UTR2", "paymentMethod": "Postpaid", "amount": "48210.75"},
            {"paymentDate": "2026-11-30", "utrNumber": 99123, "paymentMethod": "NEFT_ADJ", "amount": -312.4},
            {"paymentDate": "2026-12-01", "utrNumber": "UTR4", "paymentMethod": "prepaid", "amount": 7},
            {"paymentDate": "2026-10-31", "utrNumber": "UTR5", "paymentMethod": "prepaid", "amount": 9},
            {"paymentDate": "2026-11-21", "utrNumber": None, "paymentMethod": None, "amount": None},
        ],
        "DBCC": [{"paymentDate": "2026-12-02", "utrNumber": "X", "paymentMethod": "prepaid", "amount": 1.0}],
        "FMCC": [
            {"paymentDate": "2026-11-11", "utrNumber": "F1", "paymentMethod": "prepaid", "amount": 0.1},
            {"paymentDate": "2026-11-12", "utrNumber": "F2", "paymentMethod": "prepaid", "amount": 0.2},
            {"paymentDate": "2026-11-13", "utrNumber": "F3", "paymentMethod": "postpaid", "amount": 1234567.895},
        ],
    }

    class Portal:
        def __init__(self, account):
            if account == "EXIM":
                raise RuntimeError("login ended <please sign in again> & retry " + "x" * 200)
            self.account = account

        def payment_history(self, _start, _end):
            return payouts[self.account]

    cases = []
    for today in ("2026-12-03", "2026-01-03"):
        with Patch() as p:
            p(clients, "myntra", Portal)
            p(clients, "myntra_done", quiet)
            p(telegram, "send", quiet)
            p(dashboard, "publish", quiet)
            cases.append(capture(m.BOT, lambda t=today: m.run(Namespace(today=t, no_telegram=False))))
    return cases


CASES = {"payment": payment}


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    import logging
    logging.disable(logging.CRITICAL)
    for name, make in CASES.items():
        for i, bundle in enumerate(make(), 1):
            path = OUT / f"{name}_{i}.json"
            path.write_text(json.dumps(bundle, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
            print(f"wrote {path.relative_to(RUST.parent)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
