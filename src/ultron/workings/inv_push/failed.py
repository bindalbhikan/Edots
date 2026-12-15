"""Retry the listings selected on each warehouse's Failed tab.

With RUST_SHADOW on, the run records what each page showed (the "showing N records" phrases, the retry form, the
listing checkboxes, the pager links) and each retry's answer, in the order they came (`shadow_*` below); the Rust
shadow (rust/crates/ultron-workings/src/inv_retry.rs) walks the same pages on that record and compares.
"""
import re

from ultron.core.html import parse, text_of
from ultron.portals.omsguru import BASE_URL, OmsGuruError

from ..core import rust_shadow

PAGE = BASE_URL + "/channel_listings/failed"
ACTION = BASE_URL + "/channel_listings/process_failed_listings/1"
FIELD = "data[ChannelCompanySkusWarehouse][][id]"
COMMAND = "Retry Push Inventory for Selected Listings"
SHOWING = re.compile(r"showing [0-9,]+ records out of [0-9,]+ total", re.I)


def shadow_page(soup) -> dict:
    """What the walk reads on one Failed tab page (recording only)."""
    form = soup.select_one(f'form[action="{ACTION}"]')
    return {
        "showing": SHOWING.findall(soup.text()),
        "form": None if form is None else {
            "method": form.attr("method", ""),
            "inputs": [[i.attr("name"), i.attr("value", "")] for i in form.select("input[name]")]},
        "boxes": [[i.attr("name"), i.attr("value")] for i in soup.select("input.channel_listings_cb_select")],
        "links": [h for h in (a.attr("href") for a in soup.select("a[href]")) if h and "/failed/page:" in h],
    }


def shadow_add(rec, event: dict, soup=None) -> None:
    """One step of the walk, in order (recording only: a failure turns recording off, never stops the run)."""
    if not rec.on:
        return
    try:
        if soup is not None:
            event["page"] = shadow_page(soup)
        rec.add("steps", event)
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        rec.put("steps_error", str(exc))
        rec.on = False


def retry_failed(client, dry_run=False):
    rec = rust_shadow.rec()
    warehouses = client.warehouses()
    shadow_add(rec, {"kind": "warehouses", "ids": [str(w) for w in warehouses]})
    if not warehouses:
        raise OmsGuruError("Cannot identify warehouses for the Failed tab")
    processed = 0
    for warehouse in warehouses:
        client.set_warehouse(warehouse)
        shadow_add(rec, {"kind": "warehouse", "id": str(warehouse)})
        seen = set()
        walked_at = -1
        page = 1
        while True:
            url = PAGE if page == 1 else f"{PAGE}/page:{page}"
            if page > 1:
                response = client.s.get(url, timeout=client.timeout)
                if response.status_code == 404:
                    shadow_add(rec, {"kind": "page", "url": url, "status": 404})
                    # The pager can outlive the queue while OMSGuru processes a batch.
                    fresh = parse(client.get(PAGE).text)
                    shadow_add(rec, {"kind": "fresh", "url": PAGE, "status": 200}, fresh)
                    if re.search(r"showing 0 records out of 0 total", fresh.text(), re.I):
                        break
                    if any(i["value"] not in seen for i in fresh.select("input.channel_listings_cb_select")):
                        page = 1
                        continue
                    if not fresh.select_one('a[href$="/failed/page:2"]'):
                        break  # one page left, every row on it already retried in this run
                    if processed > walked_at:
                        # Retried rows that failed again fill page 1: walk the pages again, skipping them.
                        walked_at = processed
                        page = 1
                        continue
                    raise OmsGuruError("Failed queue pagination unavailable before completion")
                if not 200 <= response.status_code < 300:     # raise_for_status stops the run here
                    shadow_add(rec, {"kind": "page", "url": url, "status": response.status_code})
                response.raise_for_status()
                soup = parse(response.text)
                shadow_add(rec, {"kind": "page", "url": url, "status": response.status_code}, soup)
            else:
                soup = parse(client.get(url).text)
                shadow_add(rec, {"kind": "page", "url": url, "status": 200}, soup)
            count = re.search(r"showing [0-9,]+ records out of ([0-9,]+) total", soup.text(), re.I)
            form = soup.select_one(f'form[action="{ACTION}"]')
            if not count or not form or form.attr("method", "").lower() != "post":
                raise OmsGuruError("Failed listing count or retry form unavailable")
            rows = [i["value"] for i in soup.select('input.channel_listings_cb_select') if i.attr("name") == FIELD]
            if not rows and int(count[1].replace(",", "")):
                raise OmsGuruError("Failed listings could not be read")
            ids = [value for value in rows if value not in seen]
            if ids and not dry_run:
                data = {i["name"]: i.attr("value", "") for i in form.select("input[name]")}
                if data.get("data[Click][command]") != COMMAND or not all(x.isdigit() for x in ids):
                    raise OmsGuruError("Failed listing retry form changed")
                data[FIELD] = ids
                response = client.s.post(ACTION, data=data, timeout=client.timeout,
                                         headers={"Referer": url, "Origin": BASE_URL})
                # Every message on the page: OMSGuru's site-wide notices are div.alert too.
                notices = [text_of(el).lower() for el in parse(response.text).select("#flashMessage, .alert")]
                shadow_add(rec, {"kind": "post", "url": ACTION, "referer": url, "data": rust_shadow.pairs(data),
                                 "status": response.status_code, "notices": notices})
                if response.status_code != 200 or not any("marked to retry inventory push successfully" in n
                                                           for n in notices):
                    raise OmsGuruError(f"Retry unconfirmed after {processed} accepted listings")
            processed += len(ids)
            seen.update(ids)
            if ids and not dry_run:
                # Accepted rows usually leave the queue immediately. Read this page again before advancing.
                continue
            if not soup.select_one(f'a[href$="/failed/page:{page + 1}"]'):
                break
            page += 1
    return processed
