"""SKU mapping in OMSGuru (owner, 31 Dec 2026): the listings without a product SKU, a SKU suggested for each, uploaded on the owner's word.

  python run.py sku-map                      reads OMSGuru, writes the list; changes nothing on OMSGuru
  python run.py sku-map --upload [--limit 1] maps the rows of the list with UPLOAD = YES (and unmaps those of its sheet UNMAP)

  Drive AGENT WORK/MASTER SHEET/SKU MAPPING.xlsx    TO MAP, UNMAP (filled by hand only), DONE (what the uploads did)

A SKU is suggested from OMSGuru's own mapping of the same SKU on its other listings, as the owner maps many listings to another
product on purpose (OUT OF STOCK, a replacement style): when they do not agree, or point to such a parking SKU, the owner decides.
"""
from __future__ import annotations

import argparse
import logging
import re
import tempfile
from collections import Counter, defaultdict
from datetime import datetime
from pathlib import Path

from python_calamine import CalamineWorkbook

from ..core import clients, telegram
from ..core.app import run_bot
from ..core.drive import XLSX, agent_folder
from ..core.xlsx import write_sheets
from ..master_sheet import pipeline as master          # the approved SKU prefixes go into its rules on import
from . import oms
from .oms import Listing

log = logging.getLogger("bindal.sku_map")

FOLDER, BOOK = "MASTER SHEET", "SKU MAPPING.xlsx"
TO_MAP, UNMAP, DONE = "TO MAP", "UNMAP", "DONE"
MAP_HEAD = ["UPLOAD", "MAP TO SKU", "LISTING SKU", "LISTING ID", "CHANNEL", "TITLE", "SUGGESTED SKU", "WHY"]
UNMAP_HEAD = ["UPLOAD", "LISTING ID", "LISTING SKU"]
DONE_HEAD = ["WHEN", "WHAT", "LISTING SKU", "LISTING ID", "PRODUCT SKU", "RESULT"]
PARKED = re.compile(r"^(OUT OF STOCK|OOS|DELIST)", re.I)
YES = "YES"


def sized(sku: str) -> str:
    """The seller SKU without its account prefix: MF-COORD-NB-B35-M -> COORD-NB-B35-M ("" when it is no sized SKU)."""
    parsed = master.L.parse_and_clean(sku)
    return parsed.normalized if parsed else ""


def suggest(listings: list[Listing], mapped: list[Listing]) -> dict[str, tuple[str, str, bool]]:
    """{listing id: (SKU, why, sure)}. sure: every other listing of that SKU goes to this product, or the product has the very name."""
    names = {x.product.upper(): x.product for x in mapped if x.product}
    wanted = {x.id: sized(x.sku) for x in listings}
    looked = set(wanted.values()) - {""}
    known: dict[str, bool] = {}
    others: dict[str, Counter] = defaultdict(Counter)
    for x in mapped:
        # reading a SKU is slow over 120,000 listings: only those that can hold a wanted one
        if x.sku not in known:
            up = x.sku.upper()
            known[x.sku] = any(w in up for w in looked) if len(looked) < 50 else True
        if known[x.sku] and x.product and (sku := sized(x.sku)) in looked:
            others[sku][x.product.upper()] += 1
    out = {}
    for x in listings:
        sku = wanted[x.id]
        seen = others.get(sku) or Counter()
        if not sku:
            out[x.id] = ("", "The listing SKU has no size or is not readable: type the SKU", False)
        elif len(seen) > 1:
            out[x.id] = ("", "Other listings of it go to different products: " + ", ".join(f"{names[p]} ({n})" for p, n in seen.most_common(4)), False)
        elif seen:
            product, n = seen.most_common(1)[0]
            what = f"{n} other listing{'s' if n > 1 else ''} of {sku} go{'es' if n == 1 else ''} to it"
            if PARKED.match(product):
                out[x.id] = (names[product], f"{what}, but it is a parking SKU: is it wanted?", False)
            elif product.rsplit("-", 1)[-1] != sku.rsplit("-", 1)[-1]:
                out[x.id] = (names[product], f"{what}, but the size differs", False)
            else:
                out[x.id] = (names[product], what, True)
        elif sku in names:
            out[x.id] = (names[sku], "OMSGuru has a product of this name", True)
        else:
            out[x.id] = ("", f"No listing is mapped to {sku} yet: is the product made in OMSGuru?", False)
    return out


def read_book(path: Path | None) -> dict[str, list[dict]]:
    """{sheet: [row by its headings]} of the saved list, texts only."""
    if path is None:
        return {}
    book, out = CalamineWorkbook.from_path(str(path)), {}
    for name in book.sheet_names:
        rows = [["" if c is None else str(int(c)) if isinstance(c, float) and c.is_integer() else str(c).strip() for c in r]
                for r in book.get_sheet_by_name(name).to_python(skip_empty_area=False)]
        head = [h.upper() for h in rows[0]] if rows else []
        out[name.strip().upper()] = [dict(zip(head, r)) for r in rows[1:] if any(r)]
    for name, need in ((TO_MAP, MAP_HEAD[:4]), (UNMAP, UNMAP_HEAD)):
        if out.get(name) and (missing := [h for h in need if h not in out[name][0]]):
            raise RuntimeError(f"{BOOK}, sheet {name}: column {', '.join(missing)} is missing")
    return out


def to_map_rows(listings: list[Listing], found: dict[str, tuple[str, str, bool]], saved: list[dict]) -> list[list]:
    """The TO MAP sheet. What the owner typed for a listing still on it (another SKU, UPLOAD = NO) stays."""
    old = {r.get("LISTING ID", ""): r for r in saved}
    rows = []
    for x in listings:
        sku, why, sure = found[x.id]
        upload, use = YES if sure else "", sku
        if was := old.get(x.id):
            typed = was.get("MAP TO SKU", "")
            if typed and typed != was.get("SUGGESTED SKU", ""):
                upload, use = was.get("UPLOAD", ""), typed
            elif was.get("UPLOAD", "").upper() not in ("", YES):
                upload = was["UPLOAD"]
        rows.append([upload, use, x.sku, x.id, x.channel, x.title, sku, why])
    return sorted(rows, key=lambda r: (r[0].upper() == YES, r[2]))       # what needs the owner first


def save(folder, path: Path, to_map: list[list], unmap: list[list], done: list[list]) -> Path:
    write_sheets(path, [(TO_MAP, MAP_HEAD, to_map), (UNMAP, UNMAP_HEAD, unmap), (DONE, DONE_HEAD, done)],
                 bold_header=True, freeze=True, auto_width=True, autofilter=True)
    if folder:
        folder.put(path, XLSX)
    return path


def rows_of(saved: dict[str, list[dict]], sheet: str, head: list[str]) -> list[list]:
    return [[r.get(h, "") for h in head] for r in saved.get(sheet, [])]


def plan_of(saved: dict[str, list[dict]], now: list[Listing], mapped: list[Listing], limit: int = 0) -> tuple[dict[Listing, str], list[Listing], list[str]]:
    """(listing -> product SKU, listings to unmap, what is left out and why), from the owner's rows with UPLOAD = YES, checked
    against OMSGuru as it is now."""
    names = {x.product.upper(): x.product for x in mapped if x.product}
    open_now = {x.id: x for x in now}
    by_id: dict[str, list[Listing]] = defaultdict(list)
    for x in mapped:
        by_id[x.id].append(x)
    chosen = lambda sheet: [r for r in saved.get(sheet, []) if r.get("UPLOAD", "").upper() == YES]  # noqa: E731
    twice = {i for i, n in Counter(r["LISTING ID"] for r in chosen(TO_MAP)).items() if n > 1}
    plan, unmap, left = {}, [], []
    for r in chosen(TO_MAP):
        lid, sku = r["LISTING ID"], r["MAP TO SKU"]
        x = open_now.get(lid)
        if x is None:
            left.append(f"{r['LISTING SKU'] or lid}: no more on Map SKUs")
        elif lid in twice:
            left.append(f"{x.sku}: twice in the list")
        elif x.sku.upper() != r["LISTING SKU"].upper():
            left.append(f"{x.sku}: the list has it as {r['LISTING SKU']}")
        elif sku.upper() not in names:
            left.append(f"{x.sku}: OMSGuru has no listing mapped to {sku or 'an empty SKU'}")
        else:
            plan[x] = names[sku.upper()]
    for r in chosen(UNMAP):
        found = by_id.get(r["LISTING ID"], [])
        if len(found) != 1 or found[0].sku.upper() != r["LISTING SKU"].upper():
            left.append(f"Unmap {r['LISTING SKU'] or r['LISTING ID']}: not one mapped listing with this id and SKU")
        elif found[0] not in unmap:
            unmap.append(found[0])
    if limit:
        plan = dict(list(plan.items())[:limit])
        unmap = unmap[:max(0, limit - len(plan))]
    return plan, unmap, left


def tell(args, lines: list[str], path: Path | None = None) -> None:
    text = "\n".join(lines)
    if args.no_telegram:
        print(text)
        return
    telegram.send(text)
    if path:
        telegram.send_document(path, BOOK)


def build(args, folder, saved, client, work: Path) -> int:
    listings = oms.unmapped(client)
    found = suggest(listings, oms.mapped(client)) if listings else {}
    rows = to_map_rows(listings, found, saved.get(TO_MAP, []))
    path = save(None if args.no_upload else folder, work / BOOK, rows, rows_of(saved, UNMAP, UNMAP_HEAD), rows_of(saved, DONE, DONE_HEAD))
    ready = sum(r[0].upper() == YES for r in rows)
    lines = ["🔗 <b>OMSGuru SKU mapping</b>", "", f"Listings without a product SKU: <b>{len(rows)}</b>"]
    if rows:
        lines += [f"Ready (UPLOAD = YES): <b>{ready}</b>", f"Need your word: <b>{len(rows) - ready}</b>", ""]
        lines += [f"• {telegram.esc(r[2])} → {telegram.esc(r[1] or '?')}" for r in rows[:10]]
        lines += [f"… {len(rows) - 10} more in the Excel"] if len(rows) > 10 else []
        lines += ["", "Nothing changed on OMSGuru. Check the Excel, then /skumap upload 1 (one listing as a test) or /skumap upload."]
    if not args.no_upload:
        lines += [f"📁 Drive: AGENT WORK / {FOLDER} / {BOOK}"]
    tell(args, lines, path if rows else None)
    return 0


def upload(args, folder, saved, client, work: Path) -> int:
    if not saved:
        raise RuntimeError(f"AGENT WORK/{FOLDER}/{BOOK} not found: run sku-map first. Nothing sent")
    before = oms.mapped(client)
    plan, unmap, left = plan_of(saved, oms.unmapped(client), before, args.limit)
    if args.dry_run:
        print(f"DRY RUN: {len(plan)} to map, {len(unmap)} to unmap, {len(left)} left out. Nothing sent.")
        print("\n".join([*(f"{x.sku} -> {sku}" for x, sku in plan.items()), *(f"unmap {x.sku}" for x in unmap), *left]))
        return 0
    when = datetime.now()
    stamp, done = f"{when:%d-%m-%Y %H:%M}", []
    if unmap:
        missed = oms.unmap_listings(client, f"sku_unmap_{when:%Y%m%d_%H%M}.csv", unmap)
        done += [[stamp, "UNMAP", x.sku, x.id, x.product, "NOT DONE" if x.id in missed else "OK"] for x in unmap]
    if plan:
        missed = oms.map_listings(client, f"sku_map_{when:%Y%m%d_%H%M}.csv", plan)
        # off the Map SKUs page is not enough: the export says which product it went to
        after = {(x.id, x.product.upper()) for x in oms.mapped(client)}
        for x, sku in plan.items():
            result = "NOT DONE" if x.id in missed else "OK" if (x.id, sku.upper()) in after else "MAPPED, BUT NOT SEEN WITH THIS SKU"
            done.append([stamp, "MAP", x.sku, x.id, sku, result])
    good = {r[3] for r in done if r[5] == "OK"}
    save(folder, work / BOOK, [r for r in rows_of(saved, TO_MAP, MAP_HEAD) if r[3] not in good],
         [r for r in rows_of(saved, UNMAP, UNMAP_HEAD) if r[1] not in good], done + rows_of(saved, DONE, DONE_HEAD))
    bad = [r for r in done if r[5] != "OK"]
    lines = ["🔗 <b>OMSGuru SKU mapping · uploaded</b>", "", f"Done and read back: <b>{len(good)}</b> of {len(done)}"]
    if bad or left:
        lines += ["", "⚠️ <b>Not done</b>", *(f"• {telegram.esc(r[2])} → {telegram.esc(r[4])}: {r[5].lower()}" for r in bad[:10]),
                  *(f"• {telegram.esc(x)}" for x in left[:10])]
    tell(args, [*lines, "", f"📁 Drive: AGENT WORK / {FOLDER} / {BOOK} (sheet {DONE})"])
    return 1 if bad else 0


def run(args) -> int:
    work = Path(tempfile.mkdtemp(prefix="sku_map_"))
    folder = agent_folder(FOLDER)
    if folder is None:
        raise RuntimeError(f"Drive folder AGENT WORK/{FOLDER} not found")
    (work / "saved").mkdir()
    saved = read_book(folder.download(BOOK, work / "saved" / BOOK))
    client = clients.omsguru(warehouse=True)          # Channel Listings has no export button before a warehouse is chosen
    return (upload if args.upload else build)(args, folder, saved, client, work)


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py sku-map", description="OMSGuru listings without a product SKU: suggest, then map on the owner's word")
    p.add_argument("--upload", action="store_true", help="map the rows of SKU MAPPING.xlsx with UPLOAD = YES on OMSGuru")
    p.add_argument("--limit", type=int, default=0, help="with --upload: at most this many listings (1 = a test)")
    p.add_argument("--dry-run", action="store_true", help="with --upload: only show what would be sent")
    p.add_argument("--no-upload", action="store_true", help="do not save the list on Drive")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    return run_bot("OMSGuru SKU mapping", p, run, argv, key="sku-map")
