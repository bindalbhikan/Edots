"""OMSGuru stock by rack: what a rack holds, the "Update InStock Qty" import (ADD / REMOVE) and the putaway an ADD waits in.

The calls come from the owner's browser captures of 3 Dec 2026 (Import Data, type 2). Every step is read back from OMSGuru:
an import counts when its notification says so, stock counts when the rack page shows it.
"""
from __future__ import annotations

import csv
import io
import logging
import re
import time
from dataclasses import dataclass
from datetime import datetime, timedelta

from edots.core import http
from edots.portals.omsguru import BASE_URL, OmsGuruClient, OmsGuruError, text_of

from ...core.html import parse

log = logging.getLogger("bindal.stock_update")

STOCK_IMPORT = "2"
IMPORT_NAME = "Update InStock Qty"
COLUMNS = ["DropshipWarehouseId", "Item SkuCode", "InventoryAction", "QtyIncludesBlocked", "Qty", "RackSpace",
           "Last Purchase Price", "Notes"]
TOTAL = re.compile(r"out of ([\d,]+) total")


@dataclass
class Putaway:
    id: str
    name: str
    status: str


def _number(text: str) -> int:
    return int(text.replace(",", "") or 0)


def rack_stock(client: OmsGuruClient, rack: str) -> dict[str, int]:
    """SKU -> good pieces in stock (not blocked by an order) in this rack of the selected warehouse. Raises unless every
    row of the rack list was read."""
    rows: list[list[str]] = []
    total = None
    for page in range(1, 500):
        html = client.get(f"{BASE_URL}/rack_spaces/index/page:{page}").text
        soup = parse(html)
        head = [text_of(th) for th in soup.select("table thead th")] or [text_of(th) for th in soup.select("table th")]
        if head[1:4] != ["RackSpace", "Sku Code", "In Stock"]:
            raise OmsGuruError(f"Rack list columns changed: {head}")
        found = TOTAL.search(text_of(soup.select_one("body")) or html)
        got = [r for r in ([text_of(td) for td in tr.select("td")] for tr in soup.select("table tbody tr")) if len(r) > 5]
        rows += got
        if found:
            total = _number(found.group(1))
        if not got or (total is not None and len(rows) >= total):
            break
    if rows and len(rows) != total:
        raise OmsGuruError(f"Rack list: {len(rows)} of {total} rows read")
    out: dict[str, int] = {}
    for r in rows:
        if r[1].upper() == rack.upper():
            out[r[2].upper()] = out.get(r[2].upper(), 0) + _number(r[3])
    log.info("Rack %s: %d SKUs, %d pieces", rack, len(out), sum(out.values()))
    return out


def import_csv(warehouse: str, rack: str, action: str, qty: dict[str, int]) -> bytes:
    out = io.StringIO()
    w = csv.writer(out, lineterminator="\r\n")
    w.writerow(COLUMNS)
    w.writerows([warehouse, sku, action, "", n, rack, "", ""] for sku, n in qty.items())
    return out.getvalue().encode("utf-8")


def _hidden(form) -> dict[str, str]:
    return {i["name"]: i.attr("value", "") for i in form.select("input[name]") if i.attr("type") == "hidden"}


def _results(client: OmsGuruClient) -> list[tuple[str, str]]:
    """(text, link of its file) of the finished stock imports in the notifications, newest first."""
    out = []
    for tr in parse(client.get(f"{BASE_URL}/notifications").text).select("table tbody tr"):
        text = re.sub(r"\s+", " ", text_of(tr))
        if "Import File" in text and IMPORT_NAME in text and "We are processing" not in text:
            # Seen / Unseen / Done changes when someone opens it: not part of the message
            link = next((str(a["href"]) for a in tr.select("a[href]") if "download" in str(a["href"])), "")
            out.append((re.sub(r"\s*(Unseen|Seen|Done|Dismiss Notification)\b", "", text).strip(), link))
    return out


def import_running(client: OmsGuruClient, minutes: int = 30) -> bool:
    """The newest stock import of the last minutes was taken and has no result yet (the portal's times are IST, as the bot's)."""
    for tr in parse(client.get(f"{BASE_URL}/notifications").text).select("table tbody tr"):
        text = re.sub(r"\s+", " ", text_of(tr))
        if "Import File" not in text or IMPORT_NAME not in text:
            continue
        at = re.search(r"[A-Z][a-z]+ \d{2}, \d{4} \d{2}:\d{2}:\d{2} [AP]M", text)
        if at is None:
            raise OmsGuruError("A stock import's notification has no time - layout changed?")
        return "We are processing" in text and datetime.now() - datetime.strptime(at.group(), "%B %d, %Y %I:%M:%S %p") < timedelta(minutes=minutes)
    return False


def _file_errors(client: OmsGuruClient, link: str) -> dict[str, str]:
    """SKU -> why, from an import's result file."""
    if not link:
        return {}
    text = client.get(link if link.startswith("http") else f"{BASE_URL}{link}").content.decode("utf-8-sig", "replace")
    return {str(r.get("Item SkuCode") or "").strip().upper(): str(r.get("File Import Errors") or "").strip()
            for r in csv.DictReader(io.StringIO(text)) if str(r.get("File Import Errors") or "").strip()}


def run_import(client: OmsGuruClient, name: str, data: bytes, wait_minutes: float = 10) -> tuple[str, dict[str, str]]:
    """Upload the CSV on Import Data and wait for its result: (OMSGuru's message, SKU -> error). Sent once, never again by
    itself: what it did is read from the rack afterwards."""
    upload = f"{BASE_URL}/import_data/upload"
    if http.json_of(client.get(upload)):
        raise OmsGuruError("Import Data already holds an uploaded file of someone else: nothing sent")
    if import_running(client):
        raise OmsGuruError("OMSGuru is still working on an earlier stock import: nothing sent")
    frame = f"{BASE_URL}/file_upload/file_upload/index/import_data"
    form = parse(client.get(frame).text).select_one("form#fileupload")
    if form is None:
        raise OmsGuruError("Import Data has no upload form - layout changed?")
    before = _results(client)
    r = client.s.post(upload, data=_hidden(form), files={"files[]": (name, data, "text/csv")}, timeout=client.timeout,
                      headers={"Referer": frame, "Origin": BASE_URL, "X-Requested-With": "XMLHttpRequest"})
    held = http.json_of(client.get(upload))
    if r.status_code != 200 or len(held) != 1 or held[0].get("error"):
        raise OmsGuruError(f"Stock file not uploaded: HTTP {r.status_code}, {len(held)} files held")
    page = f"{BASE_URL}/import_data"
    token = parse(client.get(page).text).select_one('meta[name="csrf-token"]')
    r = client.s.post(page, data={"id": STOCK_IMPORT}, timeout=client.timeout,       # the page's own call: its token as a header
                      headers={"Referer": page, "Origin": BASE_URL, "X-Requested-With": "XMLHttpRequest",
                               "X-CSRF-Token": token.attr("content", "") if token is not None else ""})
    form = parse(r.text).select_one("form#ImportDataIndexForm")
    fields = _hidden(form) if form is not None else {}
    if fields.get("data[ImportData][id]") != STOCK_IMPORT:
        raise OmsGuruError("Import Data gave no stock import form - layout changed?")
    r = client.s.post(page, data=fields, timeout=client.timeout, headers={"Referer": page, "Origin": BASE_URL})
    if r.status_code != 200:
        raise OmsGuruError(f"Stock import not accepted: HTTP {r.status_code}")
    until = time.monotonic() + wait_minutes * 60
    while time.monotonic() < until:
        time.sleep(10)
        new = [x for x in _results(client) if x not in before]
        if new:
            text, link = new[0]
            log.info("Stock import %s: %s", name, text)
            return text, _file_errors(client, link)
    raise OmsGuruError(f"Stock import {name}: no result after {wait_minutes:g} minutes")


def putaways(client: OmsGuruClient) -> list[Putaway]:
    """The newest bulk stock putaways of the selected warehouse."""
    out = []
    for tr in parse(client.get(f"{BASE_URL}/putaways").text).select("table tbody tr"):
        cells = [text_of(td) for td in tr.select("td")]
        if len(cells) > 4 and cells[0].isdigit() and "bulk_inventory" in cells[1]:
            out.append(Putaway(cells[0], cells[1].split()[0], cells[4]))
    return out


def putaway_lines(client: OmsGuruClient, putaway: str) -> dict[tuple[str, str], int]:
    """(rack, SKU) -> good pieces waiting on the putaway."""
    out: dict[tuple[str, str], int] = {}
    for table in parse(client.get(f"{BASE_URL}/putaways/view/{putaway}").text).select("table"):
        if [text_of(th) for th in table.select("th")][:4] != ["Sku Id", "Title", "Rack Space", "Good"]:
            continue
        for tr in table.select("tbody tr"):
            c = [text_of(td) for td in tr.select("td")]
            if len(c) > 3 and c[0]:
                key = (c[2].upper(), c[0].upper())
                out[key] = out.get(key, 0) + _number(c[3])
    return out


def complete_putaway(client: OmsGuruClient, putaway: str) -> None:
    """Assign it to the bot's login and complete it: its stock goes live."""
    page = f"{BASE_URL}/putaways/view/{putaway}"
    for step in ("assignToSelf", "complete"):
        form = parse(client.get(page).text).select_one(f'form[action$="/putaways/{step}/{putaway}"]')
        if form is None:
            if step == "assignToSelf":          # already assigned
                continue
            raise OmsGuruError(f"Putaway {putaway} has no Complete button")
        r = client.s.post(f"{BASE_URL}/putaways/{step}/{putaway}", data=_hidden(form), timeout=client.timeout,
                          headers={"Referer": page, "Origin": BASE_URL})
        if r.status_code != 200:
            raise OmsGuruError(f"Putaway {putaway} {step}: HTTP {r.status_code}")
    for _ in range(18):
        if next((p.status for p in putaways(client) if p.id == putaway), "") == "Completed":
            log.info("Putaway %s completed", putaway)
            return
        time.sleep(10)
    raise OmsGuruError(f"Putaway {putaway} is not Completed after 3 minutes")
