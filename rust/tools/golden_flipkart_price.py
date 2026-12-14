"""The Flipkart Final TP update's steps, sheets and message on a made-up Seller Hub: its shadow bundles as the golden
answers (rust/fixtures/golden/flipkart_price.json and flipkart_price_part.json).

`flipkart_price.pipeline.run` runs with Seller Hub stubbed. The stub calculator's settlement is 80% of the price less
a fee that steps up at Rs 300 (so settlements 200 to 214 have no price, a fee-slab gap) and skips every fifth rupee
(no exact price for those either); its reverse answers say NOT_POSSIBLE for one listing and nothing for another. The
listings go up (two increases a day, then stop), down in several steps (to the Rs 109 floor first), into the gap,
under 10% of a high MRP, and one has no price. Updates are refused for a listing's own 10% limit (retried at 9.68%),
for "2 times per day", with no reason given, and once the call itself fails. The Final TP file has an FSN at its TP,
one listed twice on Seller Hub and one not live. The second bundle is a dry run of part 2 of 3. Nothing goes on the
network, no price changes and the clock is fixed. The Rust test (crates/ultron-sales/tests/parity.rs) replays the
steps on the bundles and must find no difference.
"""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import math
import os
import tempfile
from datetime import datetime
from pathlib import Path

NOW = datetime(2026, 12, 15, 11, 5, 40)


def listings() -> list[dict]:
    rows = [  # listing id, FSN, esp, ssp, MRP
        ("LST00", "FSN00", 150, 230, 999.0),      # up 150 -> 260: two increases, then the day's limit
        ("LST01", "FSN01", 150, 230, 999.0),      # down to 40: steps of -30%, the Rs 109 floor first
        ("LST02", "FSN02", 300, 420, 999.0),      # down into the fee-slab gap (TP 205)
        ("LST03", "FSN03", 300, 420, 999.0),      # up: Flipkart holds this one to 10% a step
        ("LST04", "FSN04", 300, 420, 999.0),      # up: refused, "2 times per day"
        ("LST05", "FSN05", 300, 420, 999.0),      # up: the update call fails
        ("LST06", "FSN06", 300, 420, 999.0),      # up: refused with no reason
        ("LST07", "FSN07", 400, 560, 5000.0),     # down to 300: price under 10% of the MRP
        ("LST08", "FSN08", 300, 420, 999.0),      # reverse calculator: NOT_POSSIBLE
        ("LST09", "FSN09", None, 420, 999.0),     # no price on Flipkart
        ("LST10", "FSN10", 333, 460, 999.0),      # at its TP
        ("LST11", "FSN11", 250, 360, "1099"),     # FSN11 listed twice, MRP as a text
        ("LST12", "fsn11", 260, 370, 1099.0),
        ("LST13", "FSN13", 500, 700, 1499.0),     # down to 330: the reverse calculator gives nothing
        ("LST14", "FSN14", 180, 260, 999.0),      # up to 212, a TP inside the gap: nearest within Rs 2
        ("LST15", "FSN15", 1000, 1400, 2999.0),   # down 1000 -> 100
        ("LST16", "FSN16", 210, 300, 999.0),      # up 210 -> 300
    ]
    return [{"listing_id": lid, "product_id": fsn, "sku_id": f"SKU-{lid[3:]}", "vertical": ["kurta", "top"][i % 2],
             "esp": esp, "ssp": ssp, "mrp": mrp, "brand": "Odd"} for i, (lid, fsn, esp, ssp, mrp) in enumerate(rows)]


def settlement(sp: int) -> int:
    fee = 40 if sp < 300 else 25
    return math.floor(sp * 0.8) - fee


class Client:
    def __init__(self):
        self.all = listings()
        self.esp = {x["listing_id"]: x["esp"] for x in self.all}
        self.ups: dict[str, int] = {}

    def tier(self):
        return "GOLD"

    def seller_name(self):
        return "Made Up Seller"

    def listings(self, state, complete=True):
        return self.all

    def calculator(self, items, tier):
        out = {}
        for it in items:
            lid = it["listing_id"]
            if it.get("type") == "reverse":
                if lid == "LST13":
                    continue
                sv = it["settlement_value"]
                sp = next((p for p in range(1, 4000) if settlement(p) == sv), None)
                if lid == "LST08":
                    out[lid] = {"selling_price": 380, "settlement_status": "NOT_POSSIBLE"}
                elif sp is None:
                    out[lid] = {"selling_price": 0, "settlement_status": "DELTA_IN_SETTLEMENT_VALUE"}
                else:
                    out[lid] = {"selling_price": sp, "settlement_status": "SETTLEMENT_VALUE_ACHIEVED",
                                "fee": 12.5}
            else:
                sp = it["selling_price"]
                if lid == "LST13" and sp % 7 == 0:
                    out[lid] = {"settlement_value": None}
                else:
                    out[lid] = {"settlement_value": float(settlement(sp)) if sp % 2 else settlement(sp)}
        return out

    def update_settlement(self, sku, fsn, mrp, selling_price, esp, user_name):
        lid = "LST" + sku[4:]
        old = self.esp[lid]
        if lid == "LST03" and esp > old * 1.10:
            return {"status": "FAILURE", "errors": [{"description": "You can revise your settlement upto 10% of current value"}]}
        if lid == "LST04":
            return {"status": "FAILURE", "errors": [{"description": "You can increase the bank settlement 2 times per day"}]}
        if lid == "LST05":
            raise RuntimeError("Seller Hub answered 502")
        if lid == "LST06":
            return {"status": "FAILURE", "code": 7}
        if esp > old:
            self.ups[lid] = self.ups.get(lid, 0) + 1
        self.esp[lid] = esp
        return {"status": "SUCCESS"}


def targets(path: Path) -> None:
    import polars as pl
    fsns = ["FSN00", "FSN01", "FSN02", "FSN03", "FSN04", "FSN05", "FSN06", "FSN07", "FSN08", "FSN09", "FSN10",
            " fsn11 ", "FSN13", "FSN14", "FSN15", "FSN16", "FSNGONE"]
    tps = [260, 40, 205, 400, 360, 330, 330, 300, 340, 300, 333.4, 280, 330, 212, 100, 300, 300]
    pl.DataFrame({"Flipkart Serial Number": fsns, "Final TP": [float(t) for t in tps]}).write_excel(path)


def one(dry_run: bool, part: tuple[int, int]) -> dict:
    from ultron.workings.core import rust_shadow
    from ultron.workings.flipkart_price import master
    from ultron.workings.flipkart_price import pipeline as p

    class FixedNow(datetime):
        @classmethod
        def now(cls, tz=None):
            return NOW

    saved = {n: os.environ.get(n) for n in ("RUST_SHADOW", "FK_PRICE_MAX_STEPS")}
    undo = {name: getattr(p, name) for name in ("datetime", "output_dir")}
    undo_client, undo_out, undo_sync = p.clients.flipkart, rust_shadow.output_dir, master.sync
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        targets(out / "Final TP.xlsx")
        os.environ["RUST_SHADOW"] = "1"
        os.environ.pop("FK_PRICE_MAX_STEPS", None)
        rust_shadow.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        p.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        p.datetime = FixedNow
        p.clients.flipkart = Client
        master.sync = lambda day, rows, folder: (folder / "master.xlsx", "https://example.invalid/master")
        try:
            args = argparse.Namespace(merge=None, file=str(out / "Final TP.xlsx"), dry_run=dry_run, limit=0,
                                      part=part, no_upload=False, no_telegram=True)
            with contextlib.redirect_stdout(io.StringIO()):
                p.run(args)
            return json.loads((out / "shadow" / "flipkart-price" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            for name, value in undo.items():
                setattr(p, name, value)
            p.clients.flipkart, rust_shadow.output_dir, master.sync = undo_client, undo_out, undo_sync
            for n, v in saved.items():
                if v is None:
                    os.environ.pop(n, None)
                else:
                    os.environ[n] = v


def run() -> dict:
    return one(False, (1, 1))


def run_part() -> dict:
    return one(True, (2, 3))


if __name__ == "__main__":
    b = run()
    for row in b["price"]["steps"]:
        print(dict(row))
    print(b["report"]["text"])
    print(len(b.get("calls", [])), "calls", len(b.get("updates", [])), "updates")
    print(run_part()["price"]["steps"])
