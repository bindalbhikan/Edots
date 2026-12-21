"""The portal files the MasterSheet run fetches itself, fresh each run (owner, 3 Dec 2026): Flipkart's listings of every
state, AJIO's own inventory Excel of each brand (with stock), each Myntra account's listings report and style list
(colour). They go into the run's input/ folder and are saved in PORTAL SHEET under the names the owner used; the owner's
older FLIPKART-*.xls there are left as they are and no longer read. A portal that fails keeps the copy last saved, and
Telegram names it."""
from __future__ import annotations

import logging
import shutil
import tempfile
from collections import defaultdict
from datetime import date, timedelta
from pathlib import Path

from ..core import clients
from ..core.myntra_listings import listings_report
from ..core.xlsx import write_sheets
from ..portals.flipkart import STATES
from ..portals.myntra import ACCOUNTS
from . import legacy as L
from .xlcompat import load_workbook

log = logging.getLogger("bindal.master_sheet")

XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
FLIPKART_SAVED = "FLIPKART-LISTINGS.xlsx"
FLIPKART_FILE = "FLIPKART-LISTINGS.xls"     # its name in input/: the tool tells a Flipkart file by .xls
FLIPKART_COLUMNS = {"Product Title": "title", "Seller SKU Id": "sku_id", "Flipkart Serial Number": "product_id",
                    "Listing ID": "listing_id"}
AJIO_EXPORT, AJIO_MISSING = "AJIO-INV-", "AJIO-LISTING-"      # the portal's Excel; the listings it leaves out
AJIO_COLUMNS = ["JioCode", "EAN", "Seller Style Code", "Seller SKU", "Size", "Color", "HSN", "MRP", "Trade discount"]


def superseded(name: str, names) -> bool:
    """An owner's file in PORTAL SHEET that a fresh one saved there replaces."""
    return name.upper().startswith("FLIPKART-") and name.lower().endswith(".xls") and FLIPKART_SAVED in names


def input_name(name: str) -> str:
    """The name a PORTAL SHEET file has in the run's input/ folder."""
    return FLIPKART_FILE if name == FLIPKART_SAVED else name


def write_flipkart(path: Path, listings: list[dict]) -> Path:
    """Seller Hub's listing file as the tool reads it: the header, a row of help text, then the listings."""
    headers = [*FLIPKART_COLUMNS, "Listing Status"]
    rows = [[x.get(k) for k in FLIPKART_COLUMNS.values()] + [STATES.get(x.get("internal_state"), x.get("internal_state"))]
            for x in listings]
    return write_sheets(path, [("Listings", headers, [[""] * (len(headers) - 1) + ["-"], *rows])])


def flipkart(out: Path) -> str:
    client = clients.flipkart()
    found: dict[str, dict] = {}
    for state in STATES:
        found.update((x["listing_id"], x) for x in client.listings(state))      # raises unless every one was read
    if not found:
        raise RuntimeError("no listings")
    write_flipkart(out / FLIPKART_SAVED, list(found.values()))
    return f"Flipkart {len(found):,}"


def brand_name(value) -> str:
    """A brand as MASTER DATA spells it: FASHFUN CLOTHING -> Fashfun, FYRE-ROSE -> Fyre Rose."""
    raw = L.text(value).replace("-", " ")
    low = L.canonical_brand(raw.lower())
    return low if low == L.canonical_brand(raw.upper()) else raw.title()    # the same for both: the tool knows the brand


def ajio(out: Path) -> str:
    """Each brand's inventory Excel as the portal gives it. Active listings it leaves out (3 Dec 2026: 64 of LEIA's 3,409,
    all FSH- SKUs) go into AJIO-LISTING-<BRAND>.xlsx in the same layout, without stock columns."""
    client = clients.ajio()
    brands = defaultdict(list)
    for x in client.listings():         # raises unless every one was read
        style = x["product"]["style"]
        if not L.text(style.get("brand")) or not style.get("brandId"):
            raise RuntimeError(f"AJIO listing {x['jioCode']} has no brand")
        brands[style["brandId"], style["brand"]].append(x)
    files = client.inventory_exports({brand_id: brand for brand_id, brand in brands})
    left_out = 0
    for (brand_id, brand), listings in brands.items():
        name = brand_name(brand).upper().replace(" ", "-")
        path = out / f"{AJIO_EXPORT}{name}.xlsx"
        path.write_bytes(files[brand_id])
        codes = ajio_codes(path)
        if len(codes) < 0.7 * len(listings):
            raise RuntimeError(f"AJIO's {brand} export has {len(codes):,} of {len(listings):,} listings")
        rows = [[x["jioCode"], x.get("ean"), x.get("sellerStyleCode"), x.get("sellerSKU"), x["product"].get("size"),
                 x["product"].get("color"), x["product"]["style"].get("hsn"), x["product"].get("mrp"), x.get("tradeDiscount")]
                for x in listings if x["jioCode"] not in codes]
        if rows:
            left_out += len(rows)
            write_sheets(out / f"{AJIO_MISSING}{name}.xlsx",
                         [(L.AJIO_SHEET_NAME, ["Catalog Data"] + [""] * (len(AJIO_COLUMNS) - 1), [AJIO_COLUMNS, *rows])])
    return f"AJIO {sum(map(len, brands.values())):,}" + (f" ({left_out} not in its Excel)" if left_out else "")


def ajio_codes(path: Path) -> set[str]:
    """The JioCodes in an AJIO inventory file."""
    wb = load_workbook(path)
    try:
        if L.AJIO_SHEET_NAME not in wb.sheetnames:
            return set()
        return {L.text(row[0]) for row in wb[L.AJIO_SHEET_NAME].iter_rows(min_row=3, values_only=True) if row and L.text(row[0])}
    finally:
        wb.close()


def myntra(account: str, out: Path) -> str:
    made, data = listings_report(account, date.today() - timedelta(days=1), ask=False)
    (out / f"MYNTRA-LISTING-{account}.csv").write_bytes(data)
    return f"Myntra {account} {made:%d %b}"


def myntra_styles(account: str, out: Path) -> str:
    portal = clients.myntra(account)
    (out / f"MYNTRA-STYLE-{account}.csv").write_bytes(portal.style_list())
    clients.myntra_done(portal, account)
    return f"Myntra {account} styles"


def refresh(folder: Path, notes: list[str], portal=None) -> list[str]:
    """Fetch them all into the run's input/ folder and, when given, the PORTAL SHEET Drive folder; what is fresh. A
    failed one goes to the notes."""
    fresh = []
    for name, old, fetch in [("Flipkart", "FLIPKART-*.xls", flipkart), ("AJIO", "AJIO-*.xlsx", ajio),
                             *((f"Myntra {a}", f"MYNTRA-LISTING-{a}.csv", lambda out, a=a: myntra(a, out)) for a in ACCOUNTS),
                             *((f"Myntra {a} style", f"MYNTRA-STYLE-{a}.csv", lambda out, a=a: myntra_styles(a, out)) for a in ACCOUNTS)]:
        with tempfile.TemporaryDirectory(prefix="portal_files_") as tmp:
            out = Path(tmp)
            try:
                fresh.append(fetch(out))
            except Exception as exc:  # noqa: BLE001 - the copy in PORTAL SHEET still counts
                log.warning("%s listings not fetched: %s", name, exc)
                notes.append(f"⚠️ {name} listings not fetched, PORTAL SHEET copy used: {str(exc)[:80]}")
                continue
            for path in folder.glob(old):
                path.unlink()
            for path in sorted(out.iterdir()):
                shutil.copy2(path, folder / input_name(path.name))
                if portal is not None:
                    try:
                        portal.put(path, XLSX if path.suffix == ".xlsx" else "text/csv")
                    except Exception as exc:  # noqa: BLE001 - the run itself has the fresh file
                        log.warning("%s not saved in PORTAL SHEET: %s", path.name, exc)
                        notes.append(f"⚠️ {path.name} not saved in PORTAL SHEET: {str(exc)[:80]}")
    log.info("Fresh from the portals: %s", fresh)
    return fresh


def ajio_brands(folder: Path) -> dict[str, str]:
    """JioCode -> brand, the brand being the one whose AJIO file has the listing (owner, 3 Dec 2026: AJIO's file has no
    brand column). A JioCode in the files of two brands is left out."""
    found = defaultdict(set)
    for path in folder.glob("AJIO-*.xlsx"):
        prefix = next((p for p in (AJIO_EXPORT, AJIO_MISSING) if path.name.upper().startswith(p)), None)
        for code in ajio_codes(path) if prefix else ():
            found[code].add(brand_name(path.stem[len(prefix or ""):]))
    return {code: next(iter(b)) for code, b in found.items() if len(b) == 1}


def set_ajio_brands(rows: list[list], brands: dict[str, str]) -> int:
    """Brand of every AJIO row from its brand file; how many changed."""
    brand, changed = L.MASTER_COLUMNS.index("Brand"), 0
    for row in rows:
        if not L.channel_label(row[2]).startswith("AJIO"):
            continue
        new = brands.get(L.text(row[1]))
        if new and row[brand] != new:
            row[brand] = new
            changed += 1
    return changed
