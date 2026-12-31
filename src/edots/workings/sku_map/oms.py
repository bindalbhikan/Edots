"""OMSGuru's listings without a product SKU (Map SKUs), and the two bulk imports that map and unmap a listing."""
from __future__ import annotations

import csv
import io
import logging
import re
import time
from dataclasses import dataclass

from edots.core.html import parse
from edots.portals.omsguru import BASE_URL, OmsGuruClient, OmsGuruError, text_of

from ..portals import omsguru_import

log = logging.getLogger("bindal.sku_map")

MAP_COLUMNS = ["Channel Listing SKU Code", "Channel Listing Id", "Product SkuCode"]     # OMSGuru's own templates, 31 Dec 2026
UNMAP_COLUMNS = ["Channel Listing Id", "Channel Listing SKU Code"]
RECORDS = re.compile(r"showing \d+ records out of (\d+)")
ENTITY = re.compile(r"^[A-Z][A-Z0-9 .&'-]*\s+-\s+")     # "BINDAL EXPORTS LIMITED - Flipkart" -> "Flipkart"


@dataclass(frozen=True)
class Listing:
    id: str             # the portal's listing id
    sku: str            # the seller SKU on the portal
    channel: str = ""
    title: str = ""
    product: str = ""   # OMSGuru's product SKU, "" = not mapped


def page_listings(html: str) -> list[Listing]:
    """The listings of one Map SKUs page."""
    out = []
    for tr in parse(html).select('tr[id^="SkuRow"]'):
        value = {re.sub(r".*\[(\w+)\]$", r"\1", i["name"]): i.attr("value", "") for i in tr.select("input[name]")}
        listing = re.search(r"Channel Listing ID:\s*(\S+)", text_of(tr))
        logo = next((m.group(1) for i in tr.select("img[src]") if (m := re.search(r"/img/([\w-]+)\.png", str(i["src"])))), "")
        if not listing or not value.get("sku_name"):
            raise OmsGuruError("Map SKUs row without a listing id or SKU - layout changed?")
        out.append(Listing(listing.group(1), value["sku_name"].strip(), logo.upper(), value.get("title", "").strip()))
    return out


def unmapped(client: OmsGuruClient) -> list[Listing]:
    """Every listing OMSGuru has no product SKU for. Raises unless all of them were read."""
    out: dict[str, Listing] = {}
    total, page, html = None, 1, client.get(f"{BASE_URL}/map_skus").text
    while True:
        found = RECORDS.search(re.sub(r"\s+", " ", html))
        if total is None:
            if not found and 'id="SkuRow' in html:
                raise OmsGuruError("Map SKUs shows no record count - layout changed?")
            if not found and "map_skus" not in html:
                raise OmsGuruError("Map SKUs did not open")
            total = int(found.group(1)) if found else 0
        out.update((x.id, x) for x in page_listings(html))
        page += 1
        link = next((str(a["href"]) for a in parse(html).select("a[href]") if re.search(rf"/map_skus\S*page:{page}\b", str(a["href"]))), "")
        if len(out) >= total or not link:
            break
        html = client.get(link if link.startswith("http") else f"{BASE_URL}{link}").text
    if len(out) != total:
        raise OmsGuruError(f"Map SKUs: read {len(out)} of {total} listings")
    return list(out.values())


def mapped(client: OmsGuruClient) -> list[Listing]:
    """Every mapped listing, from OMSGuru's export."""
    text = client.export_listings().decode("utf-8-sig", "replace")
    rows = [{str(k or "").strip().casefold(): str(v or "").strip() for k, v in r.items() if not isinstance(v, list)}
            for r in csv.DictReader(io.StringIO(text))]
    if not rows or not {"channel listing sku code", "channel listing id", "product skucode"} <= rows[0].keys():
        raise OmsGuruError("The mapped listings export has no rows or other columns")
    return [Listing(r["channel listing id"], r["channel listing sku code"], ENTITY.sub("", r.get("channel name", "")), "", r["product skucode"])
            for r in rows]


def _csv(columns: list[str], rows: list[list[str]]) -> bytes:
    out = io.StringIO()
    w = csv.writer(out, lineterminator="\r\n")
    w.writerow(columns)
    w.writerows(rows)
    return out.getvalue().encode("utf-8")


def _wait(client: OmsGuruClient, done, minutes: float) -> set[str]:
    """The ids on Map SKUs once done(ids) holds, or after the wait."""
    until = time.monotonic() + minutes * 60
    while True:
        time.sleep(15)
        ids = {x.id for x in unmapped(client)}
        if done(ids) or time.monotonic() >= until:
            return ids


def map_listings(client: OmsGuruClient, name: str, plan: dict[Listing, str], minutes: float = 8) -> set[str]:
    """Map each listing to its product SKU; the listing ids still unmapped afterwards."""
    ids = {x.id for x in plan}
    omsguru_import.send(client, omsguru_import.MAP_SKUS, name, _csv(MAP_COLUMNS, [[x.sku, x.id, sku] for x, sku in plan.items()]), "SKU mapping")
    return _wait(client, lambda now: not ids & now, minutes) & ids


def unmap_listings(client: OmsGuruClient, name: str, listings: list[Listing], minutes: float = 8) -> set[str]:
    """Take the product SKU off each listing; the listing ids that did not come back to Map SKUs."""
    ids = {x.id for x in listings}
    omsguru_import.send(client, omsguru_import.UNMAP_SKUS, name, _csv(UNMAP_COLUMNS, [[x.id, x.sku] for x in listings]), "SKU unmapping")
    return ids - _wait(client, lambda now: ids <= now, minutes)
