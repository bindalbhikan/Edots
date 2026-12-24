"""Flipkart's rates of every day, as its own settlement calculator quotes them, kept in one file per month for the fee check
(workings/fee_check): Drive AGENT WORK/FLIPKART/CALCULATOR/HISTORY/FLIPKART RATE HISTORY <MON-YY>.xlsx, sheet RATES.

The calculator answers only for today and its workbook is replaced each week, so a sale's rate is lost once the sale is
over. The daily listing file run (listing_file.py, 11 AM) has every listing at hand and saves the day's rates here. A row is
one Brand x Category x Fulfilment and price slab, kept once with From Date / Till Date. Fees are without GST.

Prices are read every Rs 25 (117 calls): a slab's edge lies between the last price read in it and the first of the next.
The slab is kept by seller price (selling price less the customer's delivery fee), the amount Flipkart's bill takes the
commission on. Reads only.
"""
from __future__ import annotations

import logging
from collections import defaultdict
from datetime import date
from pathlib import Path

from ..core import rate_history
from .calculator import HIGH, LOW, profile_quotes

log = logging.getLogger("bindal.flipkart_calc.rates")

FOLDER = ("FLIPKART", "CALCULATOR", "HISTORY")
SHEET = "RATES"
STEP = 25
FEES = ["Commission %", "Fixed fee", "Collection fee", "Shipping fee"]
COLS = ["Tier", "Brand", "Category", "Fulfilment", "Seller price from", "Seller price to", *FEES]
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"


def file_name(day: date) -> str:
    return f"FLIPKART RATE HISTORY {day:%b-%y}".upper() + ".xlsx"


def slabs(points: dict[int, dict]) -> list[dict]:
    """The quotes of one group (selling price -> calculator.point) as slabs: a new one where a fee or the delivery fee
    changes (the seller price drops there), with the lowest and highest seller price read in it."""
    out: list[dict] = []
    last = None
    for sp, p in sorted(points.items()):
        now = (p["rate"], p["fixed"], p["collection"], p["shipping"], p["clf"])
        if now != last:
            out.append({"Seller price from": sp - p["clf"], "Commission %": round(p["rate"] * 100, 2), "Fixed fee": p["fixed"],
                        "Collection fee": p["collection"], "Shipping fee": p["shipping"]})
            last = now
        out[-1]["Seller price to"] = sp - p["clf"]
    return out


def today_rates(client, listings: list[dict], tier: str) -> list[dict]:
    """Today's rates of every Brand x Category x Fulfilment with an active listing (COLS)."""
    groups: dict[str, list[dict]] = defaultdict(list)
    names: dict[str, tuple] = {}
    for x in listings:
        if x.get("internal_state", "ACTIVE") != "ACTIVE":
            continue
        for profile in ("NON_FBF", "FBF"):
            if x.get("service_profile") in (profile, "FBF_AND_NON_FBF"):
                brand, category = (x.get("brand") or "").strip(), (x.get("vertical") or "").strip()
                key = f"{brand}-{category}|{profile}"
                groups[key].append(x)
                names[key] = (brand, category, profile)
    _, quotes = profile_quotes(client, tier, groups, range(LOW, HIGH + 1, STEP))
    return [{"Tier": tier, "Brand": names[key][0], "Category": names[key][1], "Fulfilment": names[key][2], **slab}
            for key, points in quotes.items() for slab in slabs(points)]


def keep(client, listings: list[dict], day: date, dest: Path) -> int:
    """Today's rates into the month's file on Drive; how many slabs were read."""
    from ..core.drive import agent_folder
    rows = today_rates(client, listings, client.tier())
    if not rows:
        raise RuntimeError("Flipkart's calculator gave no rate")
    folder, name = agent_folder(*FOLDER, create=True), file_name(day)
    old = rate_history.read(folder.cached(name, dest / "cache")).get(SHEET)
    df = rate_history.merge(old, rate_history.frame(rows, COLS, day), ("Brand", "Category", "Fulfilment"))
    path = rate_history.write(dest / name, {SHEET: df}, [SHEET], {"Seller price from", "Seller price to", *FEES})
    folder.put(path, XLSX)
    log.info("Flipkart rates of %s: %d slabs saved in %s", day, len(rows), name)
    return len(rows)
