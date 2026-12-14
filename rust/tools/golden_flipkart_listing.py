"""The Flipkart listing file's rows and message on made-up listings: its shadow bundle as the golden answer
(rust/fixtures/golden/flipkart_listing_file.json).

`flipkart_price.listing_file.run` runs with Seller Hub stubbed: listings in every state (one read short of its
count, one that moved state while reading), stock with and without FBF, counts as text, missing prices and packages,
a zero MRP, a discount that is an exact tie at the 4th decimal, deactivation and archival reasons (repeated, plain
text, blank), shipping days, no category name, a missing brand. Nothing goes on the network, Drive and Telegram are
off and the clock is fixed. The Rust test (crates/ultron-sales/tests/parity.rs) reruns the rules on the bundle and
must find no difference.
"""
from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
import tempfile
from datetime import datetime
from pathlib import Path

NOW = datetime(2026, 12, 15, 11, 4, 30)
BRANDS = ["FashFun", "All About You", "Dressberry", None]
VERTICALS = [("kurta", "Kurta"), ("top", ""), ("dress", None), ("saree", "Saree")]


def listing(i: int, state: str) -> dict:
    vertical, display = VERTICALS[i % 4]
    x = {"listing_id": f"LST{i:04d}", "sku_id": f"SKU-{(i * 37) % 50:03d}" if i % 11 else None,
         "product_id": f"FSN{i:06d}", "title": f"Made-up item {i}", "brand": BRANDS[i % 4], "vertical": vertical,
         "internal_state": state, "service_profile": ["NON_FBF", "FBF", "NON_FBF"][i % 3],
         "procurement_type": "REGULAR", "shipping_provider": "FLIPKART", "hsn": "6204", "is_discoverable": i % 5 != 0,
         "visibilityStatePostQc": "VISIBLE" if i % 6 else None, "fk_release_date": f"2026-0{1 + i % 9}-1{i % 10}",
         "url": f"/item/p/itm{i:05d}" if i % 7 else ""}
    if display is not None:
        x["vertical_display_name"] = display
    if i % 13:
        x["mrp"] = [999, 1299, 32, 0, 1499.0][i % 5]
        x["ssp"] = [449, 699, 31, 300, 749.5][i % 5]
        x["esp"] = [380, 590, 20, None, 640][i % 5]
    if i % 4:
        x["shipping_days"] = [172800, 259200, 0, 86400 * 2.5][i % 4]
    if i % 3:
        x["packages"] = {f"PKG{i}": {"weight": 0.3 + (i % 4) / 10, "length": 30, "breadth": 25, "height": 3 + i % 2},
                         "PKG0": {"weight": 9.9, "length": 1, "breadth": 1, "height": 1}}
    if state in ("INACTIVE", "INACTIVATED_BY_FLIPKART", "ARCHIVED"):
        x["reason_for_deactivation"] = [{"reason_code": "OUT_OF_STOCK", "reason_code_display_name": "Out of stock"},
                                        {"reason_code": "PRICE_ERROR"}, {"reason_code": ""}]
        if state == "ARCHIVED":
            x["reason_for_archival"] = ["SELLER_REQUEST", {"reason_code_display_name": "Out of stock"}]
    return x


def stock_of(listings: list[dict]) -> dict:
    out = {}
    for x in listings:
        i = int(x["listing_id"][3:])
        if i % 5 == 4:
            continue
        own = [{"quantity": str(i % 7), "reserved": i % 2}, {"quantity": i % 3, "reserved": None}] if i % 4 else []
        fbf = [{"quantity": 2 + i % 5}] if x["service_profile"] == "FBF" else []
        out[x["listing_id"]] = {"NON_FBF": own, "FBF": fbf}
    return out


class Client:
    last_count = 0

    def __init__(self):
        states = ["ACTIVE"] * 20 + ["INACTIVE"] * 6 + ["INACTIVATED_BY_FLIPKART"] * 3 + ["ARCHIVED"] * 4
        self.all = [listing(i, s) for i, s in enumerate(states)]

    def listings(self, state, complete=True):
        got = [x for x in self.all if x["internal_state"] == state]
        self.last_count = len(got) + (2 if state == "ARCHIVED" else 0)   # ARCHIVED read short
        if state == "INACTIVE":   # one listing moved from ACTIVE while reading: read twice, counted once
            got = [*got, {**self.all[0], "internal_state": "INACTIVE"}]
        return got

    def stock(self, listings):
        return stock_of(listings)


def run() -> dict:
    from ultron.workings.core import rust_shadow
    from ultron.workings.flipkart_price import listing_file as lf

    class FixedNow(datetime):
        @classmethod
        def now(cls, tz=None):
            return NOW

    saved = os.environ.get("RUST_SHADOW")
    undo = {"datetime": lf.datetime, "output_dir": lf.output_dir}
    undo_client, undo_out = lf.clients.flipkart, rust_shadow.output_dir
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        os.environ["RUST_SHADOW"] = "1"
        rust_shadow.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        lf.output_dir = lambda bot: (out / bot).mkdir(parents=True, exist_ok=True) or out / bot
        lf.datetime = FixedNow
        lf.clients.flipkart = Client
        try:
            with contextlib.redirect_stdout(io.StringIO()):
                lf.run(argparse.Namespace(no_upload=True, no_telegram=True))
            return json.loads((out / "shadow" / "flipkart-listing-file" / "bundle.json").read_text(encoding="utf-8"))
        finally:
            lf.datetime, lf.output_dir = undo["datetime"], undo["output_dir"]
            lf.clients.flipkart, rust_shadow.output_dir = undo_client, undo_out
            if saved is None:
                os.environ.pop("RUST_SHADOW", None)
            else:
                os.environ["RUST_SHADOW"] = saved


if __name__ == "__main__":
    print(json.dumps(run(), indent=1)[:3000])
