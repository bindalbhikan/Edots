"""Shadow bundles of the production Python rules on made-up inputs, as the golden answers of the Rust shadow ports
(rust/fixtures/golden/shadow/<bot>.json; rust/docs/shadows.md).

    python rust/tools/golden_shadow.py          (from the repo root; also run by rust/tools/golden.py)

Each case calls the same Python functions the bot's run calls, on made-up data, and records them with the same
`record` step the run uses (ultron.workings.core.rust_shadow). The Rust test (crates/ultron-workings/tests/
shadow_parity.rs) runs `ultron shadow <bot>`'s comparison on each bundle and must find no difference. Nothing goes on
the network.
"""
from __future__ import annotations

import csv
import io
import json
import os
import sys
import tempfile
from argparse import Namespace
from collections import Counter
from datetime import date
from pathlib import Path

os.environ.setdefault("ULTRON_OUTPUT", tempfile.mkdtemp(prefix="golden_shadow_"))
os.environ["RUST_SHADOW"] = "1"

RUST = Path(__file__).resolve().parents[1]
OUT = RUST / "fixtures" / "golden" / "shadow"


def save(rec, name: str) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{name}.json").write_text(json.dumps(rec.data, ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                                      encoding="utf-8")


def stock() -> None:
    """Stock-out alert: cancelled lines, a SKU not in the inventory, negative stock, sizes in their order, a style with
    no size, a tie on pace, a cover of 3 days."""
    from ultron.workings.core import rust_shadow
    from ultron.workings.stock import pipeline as p
    today, days, min_sold, cover = date(2026, 12, 14), 14, 7, 3.0
    stock_ = Counter({"KURTA-AB-1-L": 0, "KURTA-AB-1-M": 4, "KURTA-AB-1-XL": 1, "KURTA-AB-1-S": 30, "DRESS-RED": 2,
                      "COORD-AE-1-N10-34": -2, "COORD-AE-1-N10-36": 3, "SET-9-FS": 5, "SLOW-1-M": 0, "TOP-7-XXL": 1})
    lines = [
        {"status": "Shipped", "skus": [("KURTA-AB-1-L", 20), ("KURTA-AB-1-M", 14)]},
        {"status": "Delivered", "skus": [("KURTA-AB-1-XL", 9), ("DRESS-RED", 14), ("COORD-AE-1-N10-34", 7)]},
        {"status": " cancelled ", "skus": [("KURTA-AB-1-S", 50)]},
        {"status": "Cancelled Before Shipping", "skus": [("SLOW-1-M", 40)]},
        {"status": "Ready to ship", "skus": [("COORD-AE-1-N10-36", 7), ("SET-9-FS", 28), ("COMBO-X", 30)]},
        {"status": "Pending", "skus": [("SLOW-1-M", 3), ("TOP-7-XXL", 14), ("KURTA-AB-1-S", 3)]},
        {"status": "Removed before shipping", "skus": [("DRESS-RED", 100)]},
    ]
    sold = p.sold_of(lines)
    risk = p.at_risk(sold, stock_, days, min_sold, cover)
    report = p.message(risk, days, cover, today) if risk else []
    p.record(rust_shadow.start("stock"), today, days, min_sold, cover, stock_, lines, sold, risk, report)
    save(rust_shadow.rec(), "stock")
    # many SKUs: the report does not fit one message, the list goes to the Excel
    big = Counter({f"STYLE-{i:03d}-{s}": i % 3 for i in range(140) for s in ("S", "M", "L")})
    big_lines = [{"status": "Shipped", "skus": [(sku, 7 + (i % 5)) for i, sku in enumerate(big)]}]
    sold = p.sold_of(big_lines)
    risk = p.at_risk(sold, big, days, min_sold, cover)
    report = p.message(risk, days, cover, today)
    p.record(rust_shadow.start("stock"), today, days, min_sold, cover, big, big_lines, sold, risk, report)
    save(rust_shadow.rec(), "stock_big")


class FakeFolder:
    """A Drive folder in memory: name -> local file; put() keeps the file's bytes."""

    def __init__(self, files: dict[str, Path] | None = None):
        self.files = dict(files or {})

    def children(self) -> dict:
        return {n: {"id": n, "mimeType": "x"} for n in self.files}

    def download(self, name: str, dest: Path):
        if name not in self.files:
            return None
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(self.files[name].read_bytes())
        return dest

    def put(self, path: Path, mime: str = "") -> str:
        keep = Path(tempfile.mkdtemp(prefix="put_")) / path.name
        keep.write_bytes(path.read_bytes())
        self.files[path.name] = keep
        return path.name


def xlsx(rows: list[list], name: str = "x.xlsx") -> Path:
    from ultron.workings.core.xlsx import write_sheets
    return write_sheets(Path(tempfile.mkdtemp(prefix="in_")) / name, [("Sheet1", rows[0], rows[1:])])


def fixed_today(module, day: date) -> None:
    class Day(date):
        @classmethod
        def today(cls):
            return day
    module.date = Day


def stock_update_case(name: str, list_rows: list[list], last_rows: list[list] | None, rack: dict[str, int],
                      dry: bool = False, refuse: set[str] = frozenset(), sold_now: dict[str, int] | None = None) -> None:
    """One stock-update run: OMSGuru's rack in memory (REMOVE takes pieces out at once; ADD makes a putaway that the run
    completes); `refuse` = SKUs the ADD import leaves out; `sold_now` = pieces sold between the plan and the removal."""
    from ultron.workings.core import rust_shadow, telegram
    from ultron.workings.stock_update import oms
    from ultron.workings.stock_update import pipeline as p
    today = date(2026, 12, 14)
    fixed_today(p, today)
    os.environ["STOCK_UPDATE_WAREHOUSE"] = "21"
    root = FakeFolder({p.LIST: xlsx(list_rows, p.LIST)})
    last = FakeFolder({p.ADDED: xlsx(last_rows, p.ADDED)}) if last_rows else None
    day = FakeFolder()
    p.agent_folder = lambda *names, create=False: root if len(names) == 1 else (day if (create or day.files) else None)
    p.stock_days = lambda r, t: [(date(2026, 12, 13), last)] if last else []
    p.time.sleep = lambda s: None
    state = {"rack": dict(rack), "putaways": [], "sold": dict(sold_now or {})}

    def rack_stock(client, r):
        for sku, n in state.pop("sold", {}).items():
            state["rack"][sku] = state["rack"].get(sku, 0) - n
        return {k: v for k, v in state["rack"].items() if v}

    def run_import(client, name, data, wait_minutes=10):
        rows = list(csv.DictReader(io.StringIO(data.decode())))
        errors = {}
        if rows and rows[0]["InventoryAction"] == "ADD":
            lines = {}
            for r in rows:
                if r["Item SkuCode"] in refuse:
                    errors[r["Item SkuCode"]] = "SKU not found in the catalogue"
                else:
                    lines[(r["RackSpace"].upper(), r["Item SkuCode"])] = int(r["Qty"])
            state["putaways"].append([oms.Putaway("900", f"{today:%Y-%m-%d}-bulk_inventory", "Pending"), lines])
        else:
            for r in rows:
                state["rack"][r["Item SkuCode"]] = state["rack"].get(r["Item SkuCode"], 0) - int(r["Qty"])
        return "Import File Update InStock Qty done", errors

    def complete(client, pid):
        for pa, lines in state["putaways"]:
            if pa.id == pid:
                pa.status = "Completed"
                for (_, sku), n in lines.items():
                    state["rack"][sku] = state["rack"].get(sku, 0) + n

    oms.rack_stock, oms.run_import, oms.complete_putaway = rack_stock, run_import, complete
    oms.putaways = lambda client: [pa for pa, _ in state["putaways"]]
    oms.putaway_lines = lambda client, pid: next(lines for pa, lines in state["putaways"] if pa.id == pid)

    class Client:
        def set_warehouse(self, w):
            pass

    p.clients.omsguru = lambda: Client()
    telegram.send = lambda text: True
    try:
        p.run(Namespace(dry_run=dry, no_telegram=True))
    except ValueError:
        pass                    # a list the run refuses: the bundle holds the error
    save(rust_shadow.rec(), name)


def stock_update() -> None:
    head = ["SKU", "QTY"]
    stock_update_case("stock_update", [head, ["dress-a-s", 5], ["DRESS-A-M", 3.0], ["TOP-B-L", "4"], ["NEW-C-XL", 2],
                                       ["", None], ["ZERO-D", 0]],
                      [head, ["DRESS-A-S", 4], ["DRESS-A-M", 3], ["OLD-E-L", 6], ["GONE-F", 2]],
                      {"DRESS-A-S": 3, "DRESS-A-M": 5, "OLD-E-L": 6, "HAND-G": 9}, refuse={"NEW-C-XL"},
                      sold_now={"OLD-E-L": 1})
    stock_update_case("stock_update_first", [head, ["DRESS-A-S", 5], ["TOP-B-L", 1]], None, {"TOP-B-L": 4})
    stock_update_case("stock_update_dry", [head, ["DRESS-A-S", 5], ["TOP-B-L", 4]], [head, ["DRESS-A-S", 2]],
                      {"DRESS-A-S": 1, "TOP-B-L": 1}, dry=True)
    stock_update_case("stock_update_bad_list", [head, ["DRESS-A-S", 2.5], ["DRESS-A-S", 1], ["TOP-B-L", "x"],
                                                [None, 3], ["TOP-B-L", -1], ["it's", "nan"], ["TOP-B-L", 2]],
                      None, {})


CASES = {"stock": stock, "stock-update": stock_update}


def main(names: list[str]) -> int:
    for name in names or list(CASES):
        CASES[name]()
        print(f"shadow golden: {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
