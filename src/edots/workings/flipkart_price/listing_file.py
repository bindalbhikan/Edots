"""Flipkart listing file (11 AM daily): every listing of every state (active, inactive, blocked by Flipkart, ready for
activation, archived; owner, 3 Dec 2026) with its price, settlement and stock, saved to Drive AGENT WORK > FLIPKART > LISTING FILE > <Mon-YY> as
"FLIPKART LISTING FILE <dd-Mon-yy>.xlsx" (owner, 14 Nov 2026). Reads only.

Built from Seller Hub's listing table and stock call: the listing file Seller Hub itself generates
(Listings > Download) gives a link whose download path is not known yet (docs/PORTALS.md). A
listing the table did not return (it shifts while prices change) is counted in the message.

With every listing at hand, the run also saves the day's commission and fees (rates.py) for the fee check; when they cannot
be read the message says so and the listing file stands.
"""
from __future__ import annotations

import argparse
import logging
from datetime import datetime


from ..core import telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..core import clients
from ..core.xlsx import write_sheets
from ..portals.flipkart import STATES
from . import rates

log = logging.getLogger("bindal.flipkart_listing_file")

FOLDER = ("FLIPKART", "LISTING FILE")


def reasons(x: dict) -> str | None:
    """Why Flipkart or the seller took the listing off: the reasons' names."""
    found = (x.get("reason_for_deactivation") or []) + (x.get("reason_for_archival") or [])
    names = [str(r.get("reason_code_display_name") or r.get("reason_code") or "") if isinstance(r, dict) else str(r)
             for r in found]
    return ", ".join(dict.fromkeys(n for n in names if n)) or None


def rows_of(listings: list[dict], stock: dict[str, dict]) -> list[dict]:
    out = []
    for x in listings:
        st = stock.get(x["listing_id"]) or {}
        own = st.get("NON_FBF") or []
        fbf = st.get("FBF") or []
        pk = next(iter((x.get("packages") or {}).values()), {}) or {}
        mrp, ssp = x.get("mrp"), x.get("ssp")
        out.append({
            "Seller SKU Id": x.get("sku_id"), "Flipkart Serial Number": x.get("product_id"),
            "Listing ID": x.get("listing_id"), "Title": x.get("title"), "Brand": x.get("brand"),
            "Category": x.get("vertical_display_name") or x.get("vertical"), "Vertical": x.get("vertical"),
            "Listing Status": STATES.get(x.get("internal_state"), x.get("internal_state")), "MRP": mrp, "Selling Price": ssp,
            "Bank Settlement": x.get("esp"),
            "Discount %": round(1 - ssp / mrp, 4) if mrp and ssp is not None else None,
            "Service Profile": x.get("service_profile"),
            "Your Stock": sum(int(s.get("quantity") or 0) for s in own) if own else None,
            "Reserved": sum(int(s.get("reserved") or 0) for s in own) if own else None,
            "FBF Stock": sum(int(s.get("quantity") or 0) for s in fbf) if fbf else None,
            "Procurement Type": x.get("procurement_type"),
            "Shipping Days": int(x["shipping_days"] / 86400) if x.get("shipping_days") else None,
            "Shipping Provider": x.get("shipping_provider"), "HSN": x.get("hsn"),
            "Weight (kg)": pk.get("weight"), "Length (cm)": pk.get("length"), "Breadth (cm)": pk.get("breadth"),
            "Height (cm)": pk.get("height"), "Discoverable": x.get("is_discoverable"),
            "Visibility": x.get("visibilityStatePostQc"), "Live Since": x.get("fk_release_date"),
            "Deactivation Reason": reasons(x),
            "Product URL": f"https://www.flipkart.com{x['url']}" if x.get("url") else None})
    return out


SORT = ("Listing Status", "Brand", "Category", "Seller SKU Id")


def sorted_rows(rows: list[dict]) -> list[dict]:
    """The rows by status, brand, category, SKU, an empty value last in each, ties kept in their order (as pandas'
    sort_values sorted them)."""
    return sorted(rows, key=lambda r: tuple((r.get(c) is None, "" if r.get(c) is None else r.get(c)) for c in SORT))


def keep_rates(client, listings: list[dict], now: datetime) -> list[str]:
    """The day's rates into the rate history (rates.py): nothing to say when saved, a ⚠️ line when not."""
    try:
        rates.keep(client, listings, now.date(), output_dir("flipkart-rates"))
        return []
    except Exception as exc:  # noqa: BLE001 - the listing file stands; the fee check names the day as not saved
        log.exception("Flipkart rates of the day not saved")
        return [f"⚠️ Today's commission rates not saved for the fee check: {telegram.esc(str(exc)[:150])}"]


def run(args) -> int:
    now = datetime.now()
    client = clients.flipkart()
    found, short = {}, []
    for state in STATES:
        got = client.listings(state, complete=False)
        count = client.last_count or 0
        if len(got) < count:
            short.append(f"{state} {len(got):,} of {count:,}")
        found.update((x["listing_id"], x) for x in got)     # one that moved state while reading counts once
    listings = list(found.values())
    stock = client.stock(listings)
    rows = sorted_rows(rows_of(listings, stock))
    name = f"FLIPKART LISTING FILE {now:%d-%b-%y}".upper() + ".xlsx"
    out = output_dir("flipkart-listing-file") / name
    headers = list(rows[0]) if rows else []
    write_sheets(out, {"Listings": (headers, rows)}, bold_header=True, autofilter=True, freeze=(1, 1), links=True,
                 column_widths=[(0, 3, 22), (4, max(len(headers) - 1, 4), 13)])
    log.info("Written %s (%d listings)", out, len(rows))

    link = ""
    if not args.no_upload:
        from ..core.drive import DriveFile, agent_folder
        folder = agent_folder()
        for part in (*FOLDER, f"{now:%b-%y}"):
            folder = folder.subfolder(part, create=True)
        link = DriveFile(folder.put(out, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")).url
    rates_note = [] if args.no_upload else keep_rates(client, listings, now)

    active = [r for r in rows if r["Listing Status"] == "ACTIVE"]
    own = [r["Your Stock"] or 0 for r in active]
    msg = [f"📄 <b>Flipkart listing file · {now:%d %b %H:%M}</b>",
           " · ".join(f"{name.capitalize()} {n:,}" for name in STATES.values()
                      if (n := sum(r["Listing Status"] == name for r in rows))),
           f"Your stock {int(sum(own)):,} units · "
           f"out of stock (active) {sum(1 for s in own if s <= 0):,}",
           *([f"⚠️ Not all listings read: {', '.join(short)}"] if short else []),
           *rates_note,
           *([f'<a href="{link}">{telegram.esc(name)}</a>'] if link else [])]
    text = "\n".join(msg)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py flipkart-listing-file", description="Flipkart listing file, daily")
    p.add_argument("--no-upload", action="store_true", help="keep the file in output/, do not put it on Drive")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    return run_bot("Flipkart listing file", p, run, argv)
