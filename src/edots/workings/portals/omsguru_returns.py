"""OMSGuru order lookup for returns the master still shows as not received.

Same approach as the Quiry Suite tool "Order lookup to Excel"
(omsguru-order-export.js): search an identifier, open the order page, read the
item status and the status history. Only the returns still open are looked
up, so there is no bulk export to wait for (the Return Logs export is capped
at 90 days and arrives later through notifications).

A found receipt is written as a row of the old "AJIO RETURN SHEET OMS GURU"
layout, which the master script already reads.
"""
from __future__ import annotations

import logging
import re
import threading
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime

from ...core.html import parse

from .omsguru import BASE_URL, OmsGuruClient, OmsGuruError, item_status, text_of
from ..core import clients

log = logging.getLogger(__name__)


def same_sku(report_sku: str, oms_sku: str) -> bool:
    """The report adds a brand prefix (LEA-/LA-/FSH-/MUR-...) that OMSGuru does not have."""
    a, b = (report_sku or "").upper(), (oms_sku or "").upper()
    return bool(a and b) and (a == b or a.endswith("-" + b))


RETURN_LOG = re.compile(r"Return Log\s+(RT\d+)\s*\(\s*(\d{4}-\d{2}-\d{2})\s*\)")
RECEIVED_LABELS = ("Partial Cancelled Return Received", "Cancelled Return Received",
                   "Partial Return Received", "Return Received")
# Return-side labels shown in an item's return block, just before "Return Reason" (a customer
# return) or "Return Comments" (a cancellation, which has no reason)
RETURN_LABEL = re.compile(r"(Partial Cancelled Return Received|Cancelled Return Received|Partial Return Received|"
                          r"Return Received|Return Rejected|Return Init|Cancel Init)\s+Return (?:Reason|Comments)")
TRACKER = re.compile(r"^\s*([A-Za-z0-9]+)\s*(?:\(\s*([^)]+?)\s*\))?")


def parse_order_page(html: str) -> tuple[list[dict], dict]:
    """([{sku, status, log, received_on}] per item, {forward_awb, carrier, latest}) of one order page.

    The item table shows the forward status ("Delivered"); the return block under
    each item carries the return status and, once the warehouse booked it in,
    "Return Log RT260459 ( 2026-10-05)". That Return Log line is what proves a
    receipt, so an item counts as received only when it has one. The order's
    "Shipment Tracker" is the forward AWB.
    """
    soup = parse(html)
    if soup.select_one("#ClientIndexForm"):
        raise OmsGuruError("Got the login page instead of the order page")
    info = {}
    for dt in (soup.select_one("#tab-details") or soup).select("dt"):
        dd = dt.next_sibling("dd")
        info.setdefault(text_of(dt).rstrip(":").strip().lower(), text_of(dd))
    tracker = TRACKER.match(info.get("shipment tracker", "") or "")
    latest = ""
    for table in soup.select("table"):
        first = table.select_one("tr")
        head = [text_of(c).lower() for c in first.children("th", "td")] if first else []
        if head[:2] == ["status", "timestamp"]:
            row = table.select("tr")[1:2]
            if row:
                latest = text_of(row[0].select_one("td, th"))
            break
    order = {"forward_awb": tracker.group(1) if tracker else "",
             "carrier": (tracker.group(2) if tracker and tracker.group(2) else info.get("shipping company", "")),
             "latest": latest}

    items = []
    for tr in soup.select("#order-items tbody tr[data-id]"):
        cells, seg = tr.children("td"), text_of(tr)
        # the SKU has its own element: the words around it change (25 Dec 2026: "Tag Loop: Enter Tag Loop" came between Qty and SKU,
        # was read as the SKU, and pieces received in OMSGuru were called missing)
        sku = text_of(tr.select_one("span.sku") or (cells[1] if len(cells) > 1 else None)).split(" - ")[0].split(" ")[0]
        log_hit = RETURN_LOG.search(seg)
        ret = RETURN_LABEL.search(seg)
        items.append({
            "sku": sku,
            "status": ret.group(1) if ret else item_status(text_of(tr.select_one("span.status")) or seg[:300]),
            "log": log_hit.group(1) if log_hit else "",
            "received_on": datetime.strptime(log_hit.group(2), "%Y-%m-%d") if log_hit else None,
        })
    if not items or not all(i["sku"] for i in items):       # never "no such item": the caller would take the piece for missing
        raise OmsGuruError("The items of the order page could not be read - layout changed?")
    return items, order


class ReturnLookup:
    """Return lookups on the shared OMSGuru client; order pages are read once per run."""

    def __init__(self, client: OmsGuruClient):
        self.client = client
        self.workers = client.workers
        self.pages: dict[str, tuple] = {}
        self._lock = threading.Lock()

    @classmethod
    def from_env(cls) -> "ReturnLookup":
        client = clients.omsguru()
        return cls(client)

    def search(self, term: str, kind: str = "AWB") -> list[str]:
        return self.client.search(term, kind)

    def order(self, order_id: str) -> tuple[list[dict], dict]:
        with self._lock:
            hit = self.pages.get(order_id)
        if hit is None:
            hit = parse_order_page(self.client.get(f"{BASE_URL}/orders/view/{order_id}").text)
            with self._lock:
                self.pages[order_id] = hit
        return hit

    def lookup(self, ret: dict) -> dict | None:
        """What OMSGuru knows about one return, or None when no order matches.

        ret: {return_awb, forward_awb, order_id, sku, invoice} and `ours`, our own SKU of a
        listing whose name differs (MasterSheet), which is the one OMSGuru shows.
        Returns {status, forward_awb, carrier, received_row}; received_row is a
        row of the return sheet when the warehouse booked the return in. An order with none
        of the two SKUs answers with no status, but for one that holds a single item.
        """
        ids: list[str] = []
        for term, kind in ((ret.get("return_awb"), "AWB"), (ret.get("forward_awb"), "AWB"), (ret.get("order_id"), "order")):
            ids = self.search(str(term or ""), kind)
            if ids:
                break
        best = None
        pages = [self.order(oid) for oid in ids]
        skus = {item["sku"].upper() for items, _ in pages for item in items}
        only = len(ids) == 1 and len(pages[0][0]) == 1
        known = any(same_sku(ret.get(k) or "", s) for k in ("sku", "ours") for s in skus)
        for items, order in pages:
            for item in items:
                if not (same_sku(ret.get("sku") or "", item["sku"]) or same_sku(ret.get("ours") or "", item["sku"]) or only and not known):
                    continue
                received = None
                if item["log"]:
                    status = item["status"] if item["status"] in RECEIVED_LABELS else "Return Received"
                    received = {
                        "Return Log ID": item["log"], "Channel Name": "AJIO (order lookup)",
                        "Invoice Number": ret.get("invoice"), "Order Number": ret.get("order_id"),
                        "Item SkuCode": item["sku"] if same_sku(ret.get("sku") or "", item["sku"]) else ret.get("sku") or item["sku"],
                        "Return Tracker": ret.get("return_awb"),
                        "FWD Tracker": order["forward_awb"] or ret.get("forward_awb"), "Order Status": status,
                        "Received On": item["received_on"], "DATE": item["received_on"],
                    }
                result = {"status": (received or {}).get("Order Status") or item["status"] or order["latest"],
                          "forward_awb": order["forward_awb"], "carrier": order["carrier"], "received_row": received}
                if received:
                    return result
                best = best or result
        if best is None and ids:
            # Order found but no item with this SKU: still good for the forward AWB.
            _, order = self.order(ids[0])
            best = {"status": "", "forward_awb": order["forward_awb"], "carrier": order["carrier"], "received_row": None}
        return best

    def lookup_many(self, returns: list[dict]) -> tuple[list[tuple[dict, dict]], list[dict]]:
        """([(return, lookup result)] for every return OMSGuru knows, the returns whose lookup failed: nothing is known of those)."""
        found, failed = [], []

        def one(ret):
            try:
                return ret, self.lookup(ret), None
            except Exception as exc:  # noqa: BLE001 - one bad lookup must not stop the rest
                return ret, None, exc

        with ThreadPoolExecutor(max_workers=self.workers) as pool:
            for n, (ret, res, err) in enumerate(pool.map(one, returns), 1):
                if err is not None:
                    failed.append(ret)
                    log.warning("OMSGuru lookup failed: %s", err)
                elif res:
                    found.append((ret, res))
                if n % 100 == 0:
                    log.info("OMSGuru lookups: %d/%d", n, len(returns))
        received = sum(1 for _, r in found if r["received_row"])
        log.info("OMSGuru: %d returns looked up, %d found, %d received, %d failed",
                 len(returns), len(found), received, len(failed))
        return found, failed
