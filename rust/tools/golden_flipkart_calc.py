"""The Flipkart calculator's slabs, tables and message on a made-up calculator: its shadow bundle as the golden
answer (rust/fixtures/golden/flipkart_calc.json).

`flipkart_price.calculator.run` runs with Seller Hub stubbed: active listings of three brands and two categories,
each fulfilment profile (FBF, NON_FBF, both), packages whose sizes print long (0.1 + 0.2), a brand missing, and a
group whose answers never carry a national split (named unavailable). The calculator stub prices with Flipkart's
formula (logistics fee and commission by slab, a fixed fee that steps up, pick and pack for FBF, TCS telling the
product GST), now and then a payout Rs 1 off the formula and an answer for another price; its reverse answers are off
by Rs 1 at times and missing for one listing. The Final TP file has a lower-case FSN, a half-rupee TP, a repeat and an
FSN not listed. Prices are read from 100 to 600 only (the real run reads to 3,000) to keep the fixture small. Nothing
goes on the network and the clock is fixed. The Rust test (crates/ultron-sales/tests/parity.rs) reruns the rules on
the bundle and must find no difference. `run(book=...)` also keeps the workbook the run wrote
(base64 in rust/fixtures/golden/flipkart_calc_book.json), with its creation time fixed: the Rust workbook
(crates/ultron-sales/src/flipkart_calc_book.rs) is compared with it cell by cell, styles included.
"""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
import shutil
import tempfile
from datetime import datetime
from pathlib import Path

NOW = datetime(2026, 12, 14, 7, 0, 12)
BRANDS = ["FashFun", "All About You", "Dressberry"]


def listings() -> list[dict]:
    out = []
    profiles = ["NON_FBF", "FBF", "FBF_AND_NON_FBF"]
    for i in range(14):
        brand = BRANDS[i % 3] if i != 13 else None
        weight = [0.1 + 0.2, 0.25, 0.5][i % 3] if i % 4 else 0.3
        out.append({"listing_id": f"LST{i:03d}", "product_id": f"FSN{i:05d}", "sku_id": f"SKU-{(i * 7) % 20:02d}",
                    "brand": brand, "vertical": ["kurta", "top"][i % 2], "mrp": 999 + 100 * (i % 4),
                    "ssp": 449 + 10 * i, "esp": 330 + 9 * i, "service_profile": profiles[i % 3],
                    "packages": {f"P{i}": {"weight": weight, "length": 30, "breadth": 25.0, "height": 3}}})
    out.append({"listing_id": "LST099", "product_id": "FSN00099", "sku_id": "SKU-99", "brand": "Odd", "vertical": "saree",
                "mrp": 1999, "ssp": 999, "esp": 700, "service_profile": "NON_FBF",
                "packages": {"P99": {"weight": 1, "length": 40, "breadth": 30, "height": 5}}})
    return out


def rate(brand, s: float) -> float:
    if brand == "FashFun":
        return 0.14
    for top, r in ((200, 0.0), (300, 0.08), (499, 0.03), (520, 0.02), (580, 0.07)):
        if s < top:
            return r
    return 0.13


def quote(x: dict, sp: int, profile: str) -> dict:
    clf = 59 if sp < 300 else 68 if sp < 500 else 91
    s = sp - clf
    fees = [{"feeKey": "platform_fee", "nationalValue": f"{round(s * rate(x['brand'], s), 2)}"},
            {"feeKey": "closing_fee", "nationalValue": "10" if sp <= 550 else "20"},
            {"feeKey": "payment_fee", "nationalValue": "0"}, {"feeKey": "forward_shipping_fee", "nationalValue": 0}]
    if profile == "FBF":
        fees.append({"feeKey": "pick_and_pack_fee", "nationalValue": "14.0"})
    total = sum(float(f["nationalValue"]) for f in fees if f["feeKey"] != "payment_fee")
    payout = round(s - total * 1.18 - s / 1.05 * 0.006) + (1 if sp % 97 == 0 else 0)
    return {"fulfilment_type": profile, "national": {"settlement_value": payout},
            "settlement_calculator": {"feeGroups": fees, "tcs": {"national": round(s / 1.05 * 0.005, 2)}}}


class Client:
    def __init__(self):
        self.all = listings()
        self.by_id = {x["listing_id"]: x for x in self.all}

    def tier(self):
        return "GOLD"

    def listings(self, state, complete=True):
        return self.all

    def answer(self, x: dict, sp: int) -> dict:
        if x["brand"] == "Odd":
            return {"selling_price": sp, "seller_price": sp - 59, "zone_level_splits": []}
        profiles = {"NON_FBF": ["NON_FBF"], "FBF": ["FBF"], "FBF_AND_NON_FBF": ["NON_FBF", "FBF"]}[x["service_profile"]]
        clf = 59 if sp < 300 else 68 if sp < 500 else 91
        return {"selling_price": sp + (1 if sp == 400 else 0), "seller_price": sp - clf, "customer_logistics_fee": clf,
                "zone_level_splits": [quote(x, sp, p) for p in profiles]}

    def calculator(self, items, tier):
        out = {}
        for it in items:
            x = self.by_id[it["listing_id"]]
            if it.get("type") == "reverse":
                if x["listing_id"] == "LST005":
                    continue
                tp = it["settlement_value"]
                profile = "FBF" if x["service_profile"] == "FBF" else "NON_FBF"
                sp = next((p for p in range(100, 601)
                           if quote(x, p, profile)["national"]["settlement_value"] >= tp), None)
                if sp is None:
                    out[x["listing_id"]] = {"selling_price": 0, "settlement_status": "NOT_POSSIBLE"}
                else:
                    out[x["listing_id"]] = {"selling_price": sp + (1 if tp % 5 == 0 else 0), "settlement_status": "OK"}
            else:
                out[x["listing_id"]] = self.answer(x, it["selling_price"])
        return out

    def rate_card(self, fsn, tier, profile):
        if fsn.endswith("1"):
            raise RuntimeError("rate card not read")
        return {"commission": {"displayName": "Commission", "slabs": {"asp": [
            {"start": 0, "end": 99999, "agreementParameters": {"fixedRate": 14}}]}}}


def targets(path: Path) -> None:
    import polars as pl
    pl.DataFrame({"Flipkart Serial Number": ["FSN00000", " fsn00001 ", "FSN00002", "FSN00002", "FSN00004", "FSN00005",
                                             "FSN00007", "FSN00099", "FSNXXXX", "FSN00010", "FSN00013", "FSN00011"],
                  "Final TP": [300.0, 250.5, 330.0, 330.0, 410.0, 280.0, 9999.0, 400.0, 300.0, 0.0, 260.0, None]}).write_excel(path)


def run(book: Path | None = None) -> dict:
    import xlsxwriter.core
    from ultron.workings.core import rust_shadow
    from ultron.workings.flipkart_price import calculator as c

    class FixedNow(datetime):
        @classmethod
        def now(cls, tz=None):
            return NOW

    saved = os.environ.get("RUST_SHADOW")
    undo = {name: getattr(c, name) for name in ("datetime", "output_dir", "LOW", "HIGH")}
    undo_client, undo_out, undo_core = c.clients.flipkart, rust_shadow.output_dir, xlsxwriter.core.datetime
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        targets(out / "Final TP.xlsx")
        os.environ["RUST_SHADOW"] = "1"
        rust_shadow.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        c.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        c.datetime, c.LOW, c.HIGH = FixedNow, 100, 600
        c.clients.flipkart = Client
        xlsxwriter.core.datetime = FixedNow          # the workbook's creation time
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                c.run(argparse.Namespace(file=str(out / "Final TP.xlsx"), no_upload=True, no_telegram=True))
            if book is not None:
                shutil.copyfile(out / "flipkart-calc" / c.NAME, book)
            return json.loads((out / "shadow" / "flipkart-calc" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            for name, value in undo.items():
                setattr(c, name, value)
            c.clients.flipkart, rust_shadow.output_dir = undo_client, undo_out
            xlsxwriter.core.datetime = undo_core
            if saved is None:
                os.environ.pop("RUST_SHADOW", None)
            else:
                os.environ["RUST_SHADOW"] = saved


if __name__ == "__main__":
    print(json.dumps(run(), indent=1)[:3000])
