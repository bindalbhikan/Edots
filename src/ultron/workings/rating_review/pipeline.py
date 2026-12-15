"""Rating and review master (the 14th of every month, 9 AM IST): one Excel of every portal style's rating counts.

For each portal style code of the master sheet (Myntra style id per account, AJIO jio colour code, Flipkart FSN):
MY SKU, MASTER STYLE CODE, PORTAL STYLE CODE, STAR RATING, REVIEW COUNT, RATING COUNT (how many buyers rated it),
LAST 30 DAYS SALE and TOTAL INVENTORY. Counts only, never a review's text (owner, 15 Dec 2026).

  ratings  Myntra: partner portal Catalog > Product Rating (seller-performance/style/ratings), every account.
           AJIO: the product page www.ajio.com/p/<jio colour code> (numUserRatings, averageRating, textReview
           totalReviews), codes not PERMANENT INACTIVE. Flipkart: no source yet, left blank and named.
  sale     OMSGuru order lines of the last RATING_SALE_DAYS (30) complete days, cancelled lines left out, on that
           portal (Myntra: that account) for the code's SKUs.
  stock    OMSGuru inventory export of every warehouse, summed over the code's SKUs.

A source that fails leaves its cells blank and is named on the NOTES sheet and in the Telegram message, never 0.
Saved as AGENT WORK/RATING REVIEW MASTER/RATING REVIEW MASTER DD-MM-YYYY.xlsx. It only reads the portals.
"""
from __future__ import annotations

import argparse
import logging
import re
import tempfile
import time
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor
from datetime import date, timedelta
from pathlib import Path

from ..core import clients, master_sheet, telegram
from ..core.app import run_bot
from ..core.config import num
from ..core.drive import agent_folder
from ..core.xlsx import write_sheets
from ..sale.oms_sales import block_for, order_lines
from ..stock.pipeline import sold_of, stock_of

log = logging.getLogger("bindal.rating_review")

FOLDER = "RATING REVIEW MASTER"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
HEADERS = ["PORTAL", "ACCOUNT", "MY SKU", "MASTER STYLE CODE", "PORTAL STYLE CODE", "STAR RATING", "REVIEW COUNT",
           "RATING COUNT", "LAST 30 DAYS SALE", "TOTAL INVENTORY", "STATUS", "REMARK"]
PORTALS = ("MYNTRA", "AJIO", "FLIPKART")
INACTIVE = "PERMANENT INACTIVE"
AJIO_PAGE = "https://www.ajio.com/p/{code}"
AJIO_RATINGS = (re.compile(r'"numUserRatings"\s*:\s*"?(\d+)"?'), re.compile(r"star ratings by (\d+) Customers", re.I))
AJIO_AVERAGE = re.compile(r'"averageRating"\s*:\s*"?([0-9.]+)"?')
AJIO_REVIEWS = re.compile(r'"textReview"\s*:\s*\{"pageNumber":\d+,"pageSize":\d+,"totalReviews"\s*:\s*(\d+)')
AJIO_PRODUCT = re.compile(r'"baseOptions"|"fnlColorVariantData"|"productDetails"|"brickName"')


def myntra_account(channel_name: str) -> str | None:
    """The Myntra account of an OMSGuru channel ("... - Myntra Dressberry CC" is DBCC); None for another portal."""
    name = channel_name.casefold()
    if "myntra" not in name:
        return None
    for key, account in (("dressberry", "DBCC"), ("murcia", "FMCC"), ("exim", "EXIM")):
        if key in name:
            return account
    return "MAIN"


def portal_of_channel(channel_name: str) -> tuple[str, str] | None:
    """(portal, account) an OMSGuru channel sells on, for this master's portals; None for the others."""
    account = myntra_account(channel_name)
    if account:
        return "MYNTRA", account
    block = block_for(channel_name)
    if block == "AJIO B2C":
        return "AJIO", ""
    if block == "FLIPKART":
        return "FLIPKART", ""
    return None


def clean_code(value) -> str:
    code = str(value or "").strip()
    return code[:-2] if code.endswith(".0") and code[:-2].isdigit() else code


def styles_of(rows) -> dict[str, list[dict]]:
    """portal -> [{"account", "code", "my_sku", "style", "skus", "shared", "status"}], one per portal style code (and
    Myntra account), from MASTER DATA rows (Channel Name, MY SKU, MASTER SKU, MASTER STYLE CODE, STATUS,
    MYNTRA STYLE ID, AJIO JIOCODE, FLIPKART FSN). shared: how many other codes of the portal (and account) list one
    of its SKUs (OMSGuru's sale and stock are by SKU, so those codes show the same SKUs' totals)."""
    found: dict[tuple, dict] = {}
    for channel, my_sku, sku, style, status, myntra_id, jio, fsn in rows:
        channel = str(channel or "").strip().upper()
        if channel in master_sheet.MYNTRA_ACCOUNT:
            portal, account, code = "MYNTRA", master_sheet.MYNTRA_ACCOUNT[channel], myntra_id
        elif "AJIO" in channel:
            portal, account, code = "AJIO", "", jio
        elif "FLIPKART" in channel:
            portal, account, code = "FLIPKART", "", fsn
        else:
            continue
        code = clean_code(code)
        if not code:
            continue
        r = found.setdefault((portal, account, code), {"portal": portal, "account": account, "code": code,
                                                       "my_sku": set(), "style": set(), "skus": set(), "status": set()})
        for key, value in (("my_sku", my_sku), ("style", style), ("skus", sku), ("status", status)):
            value = str(value or "").strip()
            if value:
                r[key].add(value.upper() if key == "skus" else value)
    out: dict[str, list[dict]] = defaultdict(list)
    for r in found.values():
        st = {s.upper() for s in r["status"]}
        r["status"] = "ACTIVE" if "ACTIVE" in st else (sorted(st)[0] if st else "")
        out[r["portal"]].append(r)
    for items in out.values():
        items.sort(key=lambda r: (r["account"], r["status"] != "ACTIVE", ", ".join(sorted(r["style"])), r["code"]))
        codes: dict[tuple, set] = defaultdict(set)
        for r in items:
            for s in r["skus"]:
                codes[(r["account"], s)].add(r["code"])
        for r in items:
            r["shared"] = len(set().union(*(codes[(r["account"], s)] for s in r["skus"])) - {r["code"]}) if r["skus"] else 0
    return out


def master_rows(dest: Path):
    df = master_sheet.load(dest, removed=False)
    cols = ["Channel Name", "MY SKU", "FINAL SKU", "FINAL MY SKU", "STATUS", "MYNTRA STYLE ID", "AJIO JIOCODE",
            "FLIPKART FSN"]
    missing = [c for c in cols if c not in df.columns]
    if missing:
        raise ValueError(f"MasterSheet MASTER DATA has no column {', '.join(missing)}")
    return df.select(cols).iter_rows()


def myntra_ratings(notes: list[str]) -> dict[str, dict]:
    """styleId -> rating counts from every Myntra account (a style's rating is the style's, whichever account lists
    it). An account that fails is named in notes."""
    from ..portals.myntra import ACCOUNTS
    out: dict[str, dict] = {}
    for account in ACCOUNTS:
        try:
            portal = clients.myntra(account)
            got, total = portal.style_ratings()
            log.info("Myntra %s: ratings of %d styles (the portal counts %d)", account, len(got), total)
            if total and len(got) < total:
                notes.append(f"MYNTRA {account}: {len(got)} of the portal's {total} rated styles came; "
                             "the others are blank")
            for sid, r in got.items():
                out.setdefault(sid, r)
            try:
                clients.myntra_done(portal, account)
            except Exception as exc:  # noqa: BLE001 - keeping the renewed cookies is not this run's work
                log.warning("Myntra %s: renewed cookies not saved (%s)", account, exc)
        except Exception as exc:  # noqa: BLE001 - one account's failure is named, the others still come
            log.warning("Myntra %s ratings failed: %s", account, exc)
            notes.append(f"MYNTRA {account}: ratings not read ({str(exc)[:160]})")
    return out


def ajio_parse(status: int, text: str) -> dict | None:
    """{"ratings", "reviews", "average"} of a product page (a count the page does not show is None); None when the
    page is not a product. Raises when the site refused the request."""
    if status == 404:
        return None
    if status != 200 or "Access Denied" in text[:3000]:
        raise RuntimeError(f"HTTP {status}, not the product page")
    ratings = next((int(m.group(1)) for rx in AJIO_RATINGS if (m := rx.search(text))), None)
    if ratings is None and not AJIO_PRODUCT.search(text):
        return None
    average = AJIO_AVERAGE.search(text)
    reviews = AJIO_REVIEWS.search(text)
    return {"ratings": ratings, "average": float(average.group(1)) if average else None,
            "reviews": int(reviews.group(1)) if reviews else None}


def ajio_ratings(codes: list[str], notes: list[str]) -> tuple[dict[str, dict], set[str]]:
    """(code -> rating counts, codes whose page is not a product). AJIO_RATING_WORKERS (6) pages at a time, each
    asked up to 3 times. When the first AJIO_BLOCK_STOP (25) pages all fail, the site is taken as refusing this
    machine and the rest is not asked; named in notes."""
    from curl_cffi import requests as cr
    workers, stop = int(num("AJIO_RATING_WORKERS", 6)), int(num("AJIO_BLOCK_STOP", 25))
    out: dict[str, dict] = {}
    gone: set[str] = set()
    failed: list[str] = []
    state = {"ok": 0, "bad": 0, "blocked": False}

    def one(code: str):
        if state["blocked"]:
            return code, "skip"
        http = cr.Session(impersonate="chrome")
        err = ""
        for attempt in range(3):
            try:
                r = http.get(AJIO_PAGE.format(code=code), timeout=30)
                return code, ajio_parse(r.status_code, r.text)
            except Exception as exc:  # noqa: BLE001 - asked again, then counted as failed
                err = str(exc)
                time.sleep(2 * (attempt + 1))
        return code, RuntimeError(err)

    with ThreadPoolExecutor(max_workers=workers) as pool:
        for code, got in pool.map(one, codes):
            if isinstance(got, str) or isinstance(got, Exception):
                failed.append(code)
                if isinstance(got, Exception):
                    state["bad"] += 1
                    if not state["ok"] and state["bad"] >= stop:
                        state["blocked"] = True
                        log.warning("AJIO: %d pages failed, none worked (%s): stopping", stop, got)
                continue
            state["ok"] += 1
            if got is None:
                gone.add(code)
            else:
                out[code] = got
    if state["blocked"]:
        notes.append(f"AJIO: the site refused this machine (the first {stop} pages failed); ratings of "
                     f"{len(failed)} codes not read")
    elif failed:
        notes.append(f"AJIO: {len(failed)} product pages failed after 3 tries; their ratings are blank")
    if out and all(r["ratings"] is None for r in out.values()):
        notes.append("AJIO: no product page showed a rating count: the page layout may have changed")
    log.info("AJIO: %d pages read, %d not a product, %d failed", len(out), len(gone), len(failed))
    return out, gone


def build(styles: dict[str, list[dict]], ratings: dict[str, dict], sold: Counter | None, stock: Counter | None,
          gone: dict[str, set], read: dict[str, bool]) -> dict[str, tuple[list, list]]:
    """{portal: (HEADERS, rows)}; a value that was not read stays None (a blank cell), never 0.
    sold: (portal, account, SKU) -> units; read: portal -> its ratings were read."""
    sheets = {}
    for portal in PORTALS:
        rows = []
        for r in styles.get(portal, []):
            got = ratings.get(portal, {}).get(r["code"])
            remark = []
            star = reviews = count = None
            if got:
                star = round(float(got["average"]), 1) if got.get("average") not in (None, "") else None
                reviews, count = got.get("reviews"), got.get("ratings")
                if count is None:
                    remark.append("no rating count on the page")
            elif r["code"] in gone.get(portal, ()):
                remark.append("product page not found")
            elif portal == "AJIO" and r["status"] == INACTIVE:
                remark.append("permanent inactive: not read")
            elif read.get(portal):
                remark.append("not in the portal's rating list" if portal == "MYNTRA" else "rating not read")
            skus = r["skus"]
            if r["shared"]:
                remark.append(f"sale and stock are its SKUs' totals, shared with {r['shared']} other code(s)")
            sale = sum(sold.get((portal, r["account"], s), 0) for s in skus) if sold is not None and skus else None
            inv = sum(stock.get(s, 0) for s in skus) if stock is not None and skus else None
            rows.append([portal, r["account"], ", ".join(sorted(r["my_sku"])), ", ".join(sorted(r["style"])),
                         r["code"], star, reviews, count, sale, inv, r["status"], "; ".join(remark)])
        sheets[portal] = (HEADERS, rows)
    return sheets


def sold_by_portal(lines: list[dict], names: dict[str, str]) -> Counter:
    """(portal, account, SKU) -> units on the order lines, cancelled lines left out."""
    sold: Counter = Counter()
    for line in lines:
        where = portal_of_channel(names.get(line.get("channel") or "", "") or "")
        if where:
            for sku, qty in sold_of([line]).items():
                sold[(*where, sku)] += qty
    return sold


def run(args) -> int:
    today = date.today()
    name = f"RATING REVIEW MASTER {today:%d-%m-%Y}.xlsx"
    if args.skip_if_done:
        folder = agent_folder(FOLDER)
        if folder and name in folder.children():
            log.info("%s is already in Drive: nothing to do", name)
            return 0
    notes: list[str] = []
    work = Path(tempfile.mkdtemp(prefix="rating_review_"))
    styles = styles_of(master_rows(work / "MasterSheet.xlsx"))
    log.info("Portal codes: %s", {p: len(v) for p, v in styles.items()})

    ratings: dict[str, dict] = {"FLIPKART": {}}
    read = {"FLIPKART": False}
    gone: dict[str, set] = {}
    notes.append("FLIPKART: ratings not read; Ultron has no Flipkart rating source yet")
    if args.skip_ratings:
        notes.append("MYNTRA, AJIO: ratings not read this run (--skip-ratings)")
    else:
        ratings["MYNTRA"] = myntra_ratings(notes)
        read["MYNTRA"] = bool(ratings["MYNTRA"])
        codes = sorted({r["code"] for r in styles.get("AJIO", []) if args.all_ajio or r["status"] != INACTIVE})
        ratings["AJIO"], gone["AJIO"] = ajio_ratings(codes[: args.limit] if args.limit else codes, notes)
        read["AJIO"] = bool(ratings["AJIO"])

    sold = stock = None
    try:
        client = clients.omsguru()
        blobs = []
        for wh in list(client.warehouses()) or [None]:
            if wh:
                client.set_warehouse(wh)
            blobs.append(client.export_inventory(wait_minutes=num("STOCK_EXPORT_WAIT_MINUTES", 12)))
        stock = stock_of(blobs)
    except Exception as exc:  # noqa: BLE001 - named, the column stays blank
        log.warning("Inventory failed: %s", exc)
        notes.append(f"TOTAL INVENTORY: OMSGuru inventory not read ({str(exc)[:160]})")
    try:
        days = int(num("RATING_SALE_DAYS", 30))
        client = clients.omsguru()
        lines, names = order_lines(client, [today - timedelta(days=i) for i in range(1, days + 1)])
        sold = sold_by_portal(lines, names)
    except Exception as exc:  # noqa: BLE001 - named, the column stays blank
        log.warning("Sale failed: %s", exc)
        notes.append(f"LAST 30 DAYS SALE: OMSGuru orders not read ({str(exc)[:160]})")

    sheets = build(styles, ratings, sold, stock, gone, read)
    summary = [[p, len(rows), sum(1 for row in rows if row[7] is not None)] for p, (_, rows) in sheets.items()]
    sheets["SUMMARY"] = (["PORTAL", "CODES", "WITH RATING COUNT"], summary)
    sheets["NOTES"] = (["NOTE"], [[n] for n in notes])
    path = write_sheets(work / name, sheets, bold_header=True, freeze=True,
                        autofilter=True, auto_width=True)
    where = f"AGENT WORK/{FOLDER}/{path.name}"
    if args.no_upload:
        where = str(path)
    else:
        folder = agent_folder(FOLDER, create=True)
        folder.put(path, XLSX)
    text = [f"⭐ <b>Rating review master · {today:%d %b}</b>",
            *(f"• {p}: {n} of {total} codes with a rating count" for p, total, n in summary)]
    if notes:
        text += ["", "⚠️ <b>Not read</b>", *(f"• {telegram.esc(n)}" for n in notes)]
    text += ["", f"Saved in {telegram.esc(where)}"]
    if args.no_telegram:
        print("\n".join(text))
    else:
        telegram.send("\n".join(text))
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py rating-review", description="Rating and review master, the 14th of every month")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    p.add_argument("--no-upload", action="store_true", help="keep the Excel locally")
    p.add_argument("--skip-ratings", action="store_true", help="sale and stock only")
    p.add_argument("--all-ajio", action="store_true", help="read the AJIO pages of permanent inactive codes too")
    p.add_argument("--limit", type=int, default=0, help="read only the first N AJIO pages (a test)")
    p.add_argument("--skip-if-done", action="store_true", help="do nothing when today's file is already in Drive")
    return run_bot("Rating review master", p, run, argv)
