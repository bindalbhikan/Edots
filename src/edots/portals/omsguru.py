"""OMSGuru (client.omsguru.com) client, the same for every seller: only the login differs
(OMSGURU_EMAIL / OMSGURU_PASSWORD / OMSGURU_OTP, from the seller's own secrets).

  login / warehouses / set_warehouse   one session, warehouse by warehouse
  list_orders / fetch_window           AJIO TAT: orders of a date window + order pages
  channels / push_inventory            inv-push: Push Inventory on every channel
  get / order_filter                   sale + VMS bots read the list pages themselves
  search                               SPF bot: the search-box autocomplete (AWB / order id)

parse_order_page() gives the "Orders" and "Status History" rows of the
OMSGuru_All_Order_Data_*.xlsx export, so the TAT engine takes them unchanged.
"""
from __future__ import annotations

from typing import TYPE_CHECKING

if TYPE_CHECKING:
    import polars as pl

import io
import json
import logging
import re
import time
import zipfile
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta
from urllib.parse import quote

from ..core import http
from ..core.html import Node, parse, text_of  # noqa: F401 - text_of is read from here by the workings

PENDING_PREFIX = "PENDING-"  # key for orders without an invoice number yet

log = logging.getLogger(__name__)

BASE_URL = "https://client.omsguru.com"
UA = ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 "
      "(KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36")
MAX_PAGES = 50                 # 300 orders per list page
# The order list stops after about 10 pages (~3,000 orders, newest first) whatever the filter, so a
# long window is listed in pieces of LIST_DAYS days, and a piece that comes back near the limit
# is split in two.
LIST_DAYS = 7
LIST_CAP = 2500
VIEW_ID = re.compile(r"/orders/view/(\d+)")
VIEW_CHANNEL = re.compile(r"/channel_companies/edit/(\d+)")

# Item statuses OMSGuru uses (from the list page's status filter), longest first so
# "Cancelled Return Received - RTO" wins over "Cancelled".
ITEM_STATUSES = sorted([
    "Pending", "New", "Packed", "Ready to ship", "Shipped", "In Transit", "Delivered",
    "Return Received - RTV", "Return Init - RTV", "Cancel Init - RTO",
    "Cancelled Return Received - RTO", "Cancelled Before Shipping", "Removed Before Shipping",
    "Cancelled", "Processing", "Return Rejected", "Partial Return Received",
    "Partial Cancelled Return Received",
    # how the order list writes them (seen 4 Nov 2026): without these, "Cancelled Return Received" read as Cancelled and the rest as blank
    "Return Received", "Return Init", "Cancel Init", "Cancelled Return Received",
], key=len, reverse=True)

ORDER_COLS = ["Input Identifier", "Internal Order ID", "Channel Order ID", "Sub-Order Internal ID",
              "SKU Code", "Qty", "Item Status", "Order Date", "Invoice Date", "SLA Date",
              "Pack Log", "Dispatch Log", "AWB / Shipment Tracker", "Shipping Company",
              "Warehouse", "Payment Mode", "Channel"]
HIST_COLS = ["Internal Order ID", "Status", "Timestamp"]


class OmsGuruError(RuntimeError):
    pass


class HttpStatus(Exception):
    """A non-200 answer, tried again by get(): a server error (5xx) or 429 is passing, any other is not."""

    def __init__(self, status: int):
        super().__init__(f"HTTP {status}")
        self.status = status
        self.transient = status >= 500 or status == 429


def _records(soup: Node) -> int:
    """The list page's "showing n records out of N": N (0 when the page says none)."""
    m = re.search(r"showing \d+ records out of (\d+)", soup.text())
    return int(m.group(1)) if m else 0


def unmanaged_rows(soup: Node) -> list[dict]:
    """The listings of one UnManaged page. A product's SKU code is on its first listing's row only."""
    out, code_of = [], {}
    for tr in soup.select("tr.hasChild"):
        listing, name = tr.select_one("input.cListingId"), tr.select_one("input.cSkuName")
        key = tr.select_one('input[name$="[channel_company_sku_id]"]')
        link, img = tr.select_one("a.PageUrl"), tr.select_one("a.PageUrl img")
        if not (listing and key and link and img):
            continue
        product = link.attr("data-id", "")
        m = re.search(r"Sku Code\s*:\s*(.+?)\s*(?:Category\s*:|$)", text_of(tr))
        if m:
            code_of[product] = m.group(1)
        sku = name.attr("value", "") if name else ""
        out.append({"id": key.attr("value", ""), "channel": (img.attr("title") or "").removesuffix(f" - {sku}"),
                    "listing": listing.attr("value", ""), "listing_sku": sku, "sku": code_of.get(product, "")})
    return out


class OmsGuruClient:
    def __init__(self, email: str, password: str, otp: str = "", workers: int = 4,
                 delay: float = 0.2, timeout: int = 60):
        self.email, self.password, self.otp = email, password, otp
        self.workers, self.delay, self.timeout = workers, delay, timeout
        self.s = http.client(timeout=timeout)
        self.s.headers.update({"User-Agent": UA, "Accept-Language": "en-US,en;q=0.9",
                               "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"})
        self.ajax: dict[str, str] = {}

    @classmethod
    def from_env(cls, **kw) -> "OmsGuruClient":
        from ..core.config import env
        client = cls(env("OMSGURU_EMAIL"), env("OMSGURU_PASSWORD"), env("OMSGURU_OTP"), **kw)
        if not client.email or not client.password:
            raise OmsGuruError("OMSGURU_EMAIL / OMSGURU_PASSWORD not set")
        return client

    # ------------------------------------------------------------ http
    def get(self, url: str, **kw) -> "http.Response":
        """GET with retries (core/retry.py). A server error (5xx, 429) or a dropped connection is tried
        up to 7 times over about 3 minutes (OMSGuru answers HTTP 500 for a few minutes at times, Nov
        2026); any other refusal 3 times. Waits 3, 6, 12, 24, 48, 60 s."""
        from ..core.retry import backoff, retry_call

        def once() -> "http.Response":
            r = self.s.get(url, timeout=self.timeout, **kw)
            if r.status_code == 200:
                if "/login" in str(r.url) and "/login" not in url:
                    raise OmsGuruError("Session expired / not logged in (redirected to /login)")
                return r
            raise HttpStatus(r.status_code)

        def tries(exc: BaseException) -> int:
            return 3 if isinstance(exc, HttpStatus) and not exc.transient else 7

        try:
            return retry_call(once, tries=tries, wait=backoff(3, 60), on=(HttpStatus, *http.FAILED),
                              log=log, what=f"GET {url[:120]}", sleep=lambda s: time.sleep(s))
        except (HttpStatus, *http.FAILED):
            raise OmsGuruError(f"GET failed after retries: {url[:160]}") from None

    def login(self) -> None:
        self.get(f"{BASE_URL}/login")
        form = {"_method": "POST", "data[Client][email]": self.email,
                "data[Client][password]": self.password, "data[Client][otp]": self.otp or "",
                "data[Client][remember_me]": "1"}
        r = self.s.post(f"{BASE_URL}/login", data=form, timeout=self.timeout,
                        headers={"Referer": f"{BASE_URL}/login", "Origin": BASE_URL})
        if r.status_code != 200 or "/login" in str(r.url) or 'id="ClientIndexForm"' in r.text:
            soup = parse(r.text)
            msg = text_of(soup.select_one(".alert, .error-message, #flashMessage")) or "unknown reason"
            raise OmsGuruError(f"OMSGuru login failed: {msg}")
        token = re.search(r'name="csrf-token" content="([^"]+)"', r.text)
        self.ajax = {"X-Requested-With": "XMLHttpRequest", "Accept": "application/json, text/javascript, */*"}
        if token:
            self.ajax["X-CSRF-Token"] = token.group(1)
        log.info("Logged in to OMSGuru as %s", self.email)

    # ------------------------------------------------------------ list
    @staticmethod
    def order_filter(start: datetime, end: datetime, channel_ids: list[str] | None = None) -> str:
        """The list page's ?filter= value: order date window, optionally only some channels."""
        f: dict = {"order_date": [start.strftime("%m/%d/%Y %I:%M %p"), end.strftime("%m/%d/%Y %I:%M %p")]}
        if channel_ids:
            f["channel_company_id"] = channel_ids
        return quote(json.dumps(f, separators=(",", ":")), safe="")


    @staticmethod
    def list_page_url(flt: str, page: int) -> str:
        return f"{BASE_URL}/orders?filter={flt}" if page == 1 else f"{BASE_URL}/orders/index/page:{page}?filter={flt}"

    # ------------------------------------------------------------ search
    def search(self, term: str, kind: str = "AWB") -> list[str]:
        """Internal order ids whose identifier of this kind matches (the search box autocomplete)."""
        if not term:
            return []
        r = self.get(f"{BASE_URL}/orders/general_search", params={"f": kind, "term": term}, headers=self.ajax)
        if not r.text.strip():      # OMSGuru's answer for no match: an empty body
            return []
        try:
            hits = http.json_of(r)
        except ValueError as exc:   # the login or an error page is not "this order does not exist"
            raise RuntimeError(f"OMSGuru search answered no JSON (HTTP {r.status_code})") from exc
        hits = [h for h in hits if isinstance(h, dict) and h.get("id")] if isinstance(hits, list) else []
        if kind == "AWB":   # the autocomplete also returns near matches
            hits = [h for h in hits if str(h.get("label", "")).upper() == term.upper()]
        return [str(h["id"]) for h in hits]

    # ------------------------------------------------------------ warehouses
    def warehouses(self) -> dict[str, str]:
        """Warehouse id -> name. A fresh login must pick one before any order page opens.
        The order list only shows the current warehouse, so every one is visited."""
        soup = parse(self.get(f"{BASE_URL}/orders").text)
        sel = (soup.select_one("#forceWarehouseSelector")
               or soup.select_one('select[id*="arehouse" i], select[name*="arehouse" i]'))
        found = {str(o.attr("value")): text_of(o) for o in (sel.select("option") if sel else [])
                 if re.fullmatch(r"\d+", str(o.attr("value") or ""))}
        log.info("Warehouses: %s", found or "none listed (using the current one)")
        return found

    def set_warehouse(self, warehouse_id: str) -> None:
        self.get(f"{BASE_URL}/orders/setCurWarehouse/{warehouse_id}")

    # ------------------------------------------------------------ exports
    def _queued_export(self, page: str, form_css: str, link_text: str, what: str,
                       wait_minutes: float, poll_seconds: int, fields: dict | None = None) -> bytes:
        """Submit an export form; OMSGuru builds the file in the background and posts a download
        link (whose text matches link_text) in the notifications. fields: what to fill in the form. The zip's CSV, as bytes."""
        page = f"{BASE_URL}{page}"
        soup = parse(self.get(page).text)
        form = soup.select_one(form_css)
        if form is None:
            raise OmsGuruError(f"No {what} export form on {page} - layout changed?")
        before = {str(a["href"]) for a in soup.select('a[href*="/orders/download/"]')}
        data = {i["name"]: i.attr("value", "") for i in form.select("input[name]")} | (fields or {})
        action = str(form["action"])
        r = self.s.post(action if action.startswith(BASE_URL) else f"{BASE_URL}{action}", data=data, timeout=self.timeout,
                        headers={"Referer": page, "Origin": BASE_URL})
        if r.status_code != 200 or "queued" not in r.text.lower():
            said = next((text_of(a) for a in parse(r.text).select("div.alert")), "")
            raise OmsGuruError(f"{what} export not queued: HTTP {r.status_code} {said}".rstrip())
        deadline = time.time() + wait_minutes * 60
        while time.time() < deadline:
            time.sleep(poll_seconds)
            soup = parse(self.get(page).text)
            for a in soup.select('a[href*="/orders/download/"]'):
                item = a.parent_of("li") or a
                if str(a["href"]) not in before and re.search(link_text, item.text(), re.I):
                    blob = self.get(str(a["href"])).content
                    with zipfile.ZipFile(io.BytesIO(blob)) as z:
                        return z.read(next(n for n in z.namelist() if n.lower().endswith(".csv")))
        raise OmsGuruError(f"{what} export not ready after {wait_minutes} minutes")

    def export_inventory(self, wait_minutes: float = 12, poll_seconds: int = 20) -> bytes:
        """The current warehouse's inventory (Products > Inventory > Export Inventory): a CSV of
        Item SkuCode / Qty / ..., usually ready within 1-10 minutes."""
        return self._queued_export("/skus/inventory", 'form[action*="/skus/exportInventory/"]', r"inventory file",
                                   "Inventory", wait_minutes, poll_seconds)

    def export_listings(self, wait_minutes: float = 15, poll_seconds: int = 20) -> bytes:
        """Every mapped channel listing (Channel Listings > Download Mapped Channel Listings): a CSV
        of Channel Name / Product SkuCode / Channel Listed Qty / Channel Max Listed Qty / Failure
        Reason / prices / Sync Mode ... (160,743 lines on 20 Oct 2026, ready in about 30 s)."""
        return self._queued_export("/channel_listings", 'form[action*="/skus/download_skus/"]',
                                   r"channel_listing_mapping", "Channel listing", wait_minutes, poll_seconds)

    def stock_log_archives(self) -> list[tuple[date, date, str, str]]:
        """Reports > Archive Logs: (first day, last day, file name, download URL) of every stock log OMSGuru has put away,
        oldest first, all warehouses in one file. Many months have two files, the second a small later one.
        A month goes there about four months later; Mar, May, Jun, Aug and Sep 2025 hardly did."""
        out = []
        for page in range(1, 50):
            soup = parse(self.get(f"{BASE_URL}/archive_logs" + (f"/index/page:{page}" if page > 1 else "")).text)
            for tr in soup.select("table tr"):
                a = tr.select_one('a[href*="/orders/download/"]')
                m = re.search(r"SkuTransactionLogs-(?:\d+-)?(\d{4}-\d\d-\d\d)-(\d{4}-\d\d-\d\d)-\S+", text_of(tr))
                if a and m:
                    out.append((date.fromisoformat(m.group(1)), date.fromisoformat(m.group(2)), m.group(0), str(a["href"])))
            if not soup.select_one(f'a[href*="page:{page + 1}"]'):
                break
        return sorted(out)

    def export_stock_log(self, start: date, end: date, wait_minutes: float = 8, poll_seconds: int = 10) -> bytes:
        """The current warehouse's stock log of these days (15 at most, the first not over 4 months ago), every SKU: a CSV of
        Sku Code / Action / Qty / Date / New In Stock / Notes."""
        name = "data[SkuTransactionLog][{}_date]"
        return self._queued_export("/sku_transaction_logs/export_form", 'form[action*="/sku_transaction_logs/export_form"]',
                                   r"sku transaction logs", "Stock log", wait_minutes, poll_seconds,
                                   {name.format("start"): start.isoformat(), name.format("end"): end.isoformat()})

    def failed_listings(self) -> list[dict]:
        """Channel Listings > Failed: channel, listing id, SKUs, qty, the failure text."""
        out = []
        for page in range(1, 30):
            url = f"{BASE_URL}/channel_listings/index/2" + (f"/page:{page}" if page > 1 else "")
            soup = parse(self.get(url).text)
            rows = soup.select("table tbody > tr")
            for tr in rows:
                tds = [text_of(td) for td in tr.children("td")]
                if len(tds) >= 7:
                    out.append({"channel": tds[1], "listing": tds[2], "listing_sku": tds[3], "sku": tds[4],
                                "qty": tds[5], "failure": tds[6]})
            if not rows or not soup.select_one(f'a[href*="page:{page + 1}"]'):
                break
        return out

    def unmanaged_count(self) -> int:
        """How many channel listings OMSGuru does not manage (Channel Listings > UnManaged)."""
        return _records(parse(self.get(f"{BASE_URL}/channel_listings/index/0").text))

    def unmanaged_listings(self) -> list[dict]:
        """Channel Listings > UnManaged: {channel (as the export's Channel Name), listing, listing_sku, sku}. Such a
        listing is linked to a product SKU but its inventory is not managed, and the mapped listings export leaves it
        out (3 Dec 2026: 458, 373 of them Amazon). sku is "" when it has none. Raises unless every one was read.
        100 a page: OMSGuru gives at most 50 pages of a list, 750 listings at its own 15 a page (31 Dec 2026: 935)."""
        out: dict[str, dict] = {}
        total, page = None, 1
        while True:
            soup = parse(self.get(f"{BASE_URL}/channel_listings/index/0/limit:100"
                                  + (f"/page:{page}" if page > 1 else "")).text)
            total = _records(soup) if total is None else total
            rows = unmanaged_rows(soup)
            out.update((r["id"], r) for r in rows)
            page += 1
            if not rows or len(out) >= total:
                break
        if len(out) != total:
            raise OmsGuruError(f"OMSGuru UnManaged listings: read {len(out)} of {total}")
        return list(out.values())

    # ------------------------------------------------------------ channels
    def channels(self, every: bool = False) -> list[dict]:
        """Channel > List Channels: id, name, channel, account, inventory sync on or off, status. The page's tabs:
        /index/1 Active, /2 Paused, /3 Disabled, /4 every channel with its Status. every=False: the Active ones only
        (what the first tab lists; inv-push and listings work on these); every=True: all of them, "active" telling."""
        out = []
        for page in ("/index/4", ""):          # the all-channels tab; the first tab if it gives no rows
            soup = parse(self.get(f"{BASE_URL}/channel_companies{page}").text)
            head = [text_of(th) for th in soup.select("table thead th")]
            col = {h: i for i, h in enumerate(head)}
            for tr in soup.select("table tbody tr"):
                a = tr.select_one('a[href*="/channel_companies/edit/"]')
                m = VIEW_CHANNEL.search(str(a["href"])) if a else None
                if not m:
                    continue
                cells = [text_of(td) for td in tr.select("td")]
                cell = lambda name: cells[col[name]] if name in col and col[name] < len(cells) else ""  # noqa: E731
                status = cell("Status") or ("Active" if page == "" else "")
                out.append({"id": m.group(1), "name": cell("Name"), "channel": cell("Channel"),
                            "account": cell("Email / UserID / Site"),
                            "inventory_sync": cell("Inventory Sync Enabled").upper() == "YES",
                            "status": status, "active": status.upper() == "ACTIVE"})
            if out:
                break
        return out if every else [c for c in out if c["active"]]

    def push_inventory(self, channel_id: str) -> str:
        """Related Actions > Push Inventory on the channel's page (all its listings). Returns the
        message OMSGuru shows after it."""
        page = f"{BASE_URL}/channel_companies/edit/{channel_id}"
        soup = parse(self.get(page).text)
        form = soup.select_one(f'form[action$="/channel_companies/pushInventory/{channel_id}"]')
        if form is None:
            raise OmsGuruError(f"No Push Inventory form on channel {channel_id}'s page - layout changed?")
        data = {i["name"]: i.attr("value", "") for i in form.select("input[name]")}
        r = self.s.post(f"{BASE_URL}{form['action']}", data=data, timeout=self.timeout,
                        headers={"Referer": page, "Origin": BASE_URL})
        if r.status_code != 200 or "/login" in str(r.url):
            raise OmsGuruError(f"Push Inventory for channel {channel_id}: HTTP {r.status_code} ({str(r.url)[:80]})")
        # OMSGuru shows site-wide notices (div.alert on every page, e.g. a Flipkart API notice since 9 Dec 2026):
        # a message already on the page before the push is a banner, not the push result.
        flash = "#flashMessage, .alert, .message, .error-message"
        banners = {text_of(el) for el in soup.select(flash)}
        res = parse(r.text)
        msg = next((t for t in (text_of(el) for el in res.select(flash)) if t and t not in banners), "")
        if re.search(r"error|fail|not allowed|invalid", msg, re.I):
            raise OmsGuruError(f"Push Inventory for channel {channel_id}: {msg[:200]}")
        return msg

    def fetch_window(self, start: datetime, end: datetime, channel_ids: list[str],
                     warehouse_ids: list[str] | None = None, skip_channel_orders: set[str] | None = None):
        """List every order in the window, warehouse by warehouse, and open the order page
        only for orders not in skip_channel_orders (orders the master already has complete)."""
        whs = warehouse_ids or list(self.warehouses()) or [None]
        skip = skip_channel_orders or set()
        import polars as pl       # only the TAT-style exports need Polars (an optional install: the core stays pure Python)
        frames_o, frames_h, errors, seen = [], [], [], set()
        for wh in whs:
            if wh:
                self.set_warehouse(wh)
            listed = self.list_orders(start, end, channel_ids)
            ids = [i for i, co in listed.items() if i not in seen and co not in skip]
            seen.update(listed)
            log.info("Warehouse %s: %d AJIO orders listed, %d complete in master (skipped), %d to open",
                     wh or "current", len(listed), len(listed) - len(ids), len(ids))
            o, h, err = self.fetch_orders(ids)
            frames_o.append(o)
            frames_h.append(h)
            errors += err
        return (pl.concat(frames_o, how="vertical_relaxed"), pl.concat(frames_h, how="vertical_relaxed"), errors)

    def list_order_ids(self, start: datetime, end: datetime, channel_ids: list[str]) -> list[str]:
        return list(self.list_orders(start, end, channel_ids))

    def list_orders(self, start: datetime, end: datetime, channel_ids: list[str]) -> dict[str, str]:
        """Internal order id (orders/view/<id>) -> AJIO channel order id, for the window, listed in
        pieces of LIST_DAYS days (the list itself stops at ~3,000 orders)."""
        ids: dict[str, str] = {}
        a = start
        while a < end:
            b = min(a + timedelta(days=LIST_DAYS), end)
            ids.update(self._list_piece(a, b, channel_ids))
            a = b
        return ids

    def _list_piece(self, start: datetime, end: datetime, channel_ids: list[str]) -> dict[str, str]:
        ids = self._list_window(start, end, channel_ids)
        if len(ids) >= LIST_CAP and end - start > timedelta(hours=12):
            mid = start + (end - start) / 2
            log.info("%d orders %s..%s, near the list limit: listed in two halves", len(ids), start, end)
            ids.update(self._list_piece(start, mid, channel_ids))
            ids.update(self._list_piece(mid, end, channel_ids))
        return ids

    def _list_window(self, start: datetime, end: datetime, channel_ids: list[str]) -> dict[str, str]:
        flt = self.order_filter(start, end, channel_ids)
        ids: dict[str, str] = {}
        for page in range(1, MAX_PAGES + 1):
            url = self.list_page_url(flt, page)
            soup = parse(self.get(url).text)
            table = soup.select_one("#order-table")
            if table is None:
                if soup.select_one("#forceWarehouseSelector"):
                    raise OmsGuruError("OMSGuru asks to select a warehouse first - call set_warehouse()")
                raise OmsGuruError(f"Orders table not found on {url} - page layout changed?")
            before = len(ids)
            for tr in table.select("tr"):
                a = tr.select_one('a[href*="/orders/view/"]')
                m = VIEW_ID.search(str(a["href"])) if a else None
                if not m:
                    continue
                co = re.search(r"OrderID\s+(\S+)", text_of(tr))
                ids.setdefault(m.group(1), co.group(1) if co else "")
            added = len(ids) - before
            has_next = soup.select_one(f'a[href*="page:{page + 1}"]') is not None
            log.info("List page %d: +%d orders (total %d)", page, added, len(ids))
            if added == 0 or not has_next:
                break
            time.sleep(self.delay)
        return ids

    # ------------------------------------------------------------ order page
    def fetch_order(self, order_id: str) -> tuple[list[dict], list[dict]]:
        html = self.get(f"{BASE_URL}/orders/view/{order_id}").text
        time.sleep(self.delay)
        return parse_order_page(html, order_id)

    def fetch_orders(self, order_ids: list[str]) -> tuple["pl.DataFrame", "pl.DataFrame", list[str]]:
        import polars as pl
        orders, hist, errors = [], [], []

        def one(oid):
            try:
                return oid, self.fetch_order(oid), None
            except Exception as exc:  # one bad page must not kill the run
                return oid, None, str(exc)

        with ThreadPoolExecutor(max_workers=max(1, self.workers)) as pool:
            for n, (oid, res, err) in enumerate(pool.map(one, order_ids), 1):
                if err:
                    errors.append(f"{oid}: {err}")
                    log.warning("Order %s failed: %s", oid, err)
                elif res is not None:          # one() gives a result whenever it gives no error
                    orders += res[0]
                    hist += res[1]
                if n % 50 == 0:
                    log.info("Fetched %d/%d order pages", n, len(order_ids))
        # every field as text, as the order page shows it (Qty a number); an order with no lines gives an empty table
        o = pl.DataFrame([{c: r.get(c) for c in ORDER_COLS} for r in orders],
                         schema={c: (pl.Int64 if c == "Qty" else pl.Utf8) for c in ORDER_COLS}, strict=False)
        h = pl.DataFrame([{c: r.get(c) for c in HIST_COLS} for r in hist], schema={c: pl.Utf8 for c in HIST_COLS}, strict=False)
        return o, h, errors


# ---------------------------------------------------------------- parsing

def _dl_map(container) -> dict[str, str]:
    out: dict[str, str] = {}
    if container is None:
        return out
    for dt in container.select("dt"):
        dd = dt.next_sibling("dd")
        key = text_of(dt).rstrip(":").strip().lower()
        if key and key not in out:
            out[key] = text_of(dd)
    return out


def sla_column(table) -> int:
    """Where the order list's SLA Date column is. Found by its header, not its place: OMSGuru added
    a column in front of it once and every order read as having no SLA."""
    heads = [text_of(th) for th in table.select("thead th")]
    if "SLA Date" not in heads:
        raise OmsGuruError("No SLA Date column on the order list - layout changed?")
    return heads.index("SLA Date")


def item_status(text: str) -> str:
    for st in ITEM_STATUSES:
        if re.search(r"(?<![A-Za-z])" + re.escape(st) + r"(?![A-Za-z])", text):
            return st
    return ""


def parse_order_page(html: str, order_id: str) -> tuple[list[dict], list[dict]]:
    soup = parse(html)
    if soup.select_one("#ClientIndexForm"):
        raise OmsGuruError("Got the login page instead of the order page")
    details = soup.select_one("#tab-details") or soup
    info = {}
    for block in details.select(".row.separateBlock") or [details]:
        for k, v in _dl_map(block).items():
            info.setdefault(k, v)
    shipping_co = info.get("shipping company", "")
    pop = soup.select_one("#popover_shipment")
    if pop:
        shipping_co = _dl_map(pop).get("shipping company", shipping_co)
    tracker = info.get("shipment tracker", "")
    if not shipping_co:
        m = re.search(r"\(\s*([^)]+?)\s*\)", tracker)
        shipping_co = m.group(1) if m else ""

    invoice = info.get("invoice number", "")
    channel_order = info.get("order", "")
    key = invoice or f"{PENDING_PREFIX}{channel_order or order_id}"
    base = {
        "Input Identifier": key, "Internal Order ID": order_id, "Channel Order ID": channel_order,
        "Order Date": info.get("order date", ""), "Invoice Date": info.get("invoice date", ""),
        "SLA Date": info.get("sla date", ""), "Pack Log": info.get("pack log", ""),
        "Dispatch Log": info.get("dispatch log", ""), "AWB / Shipment Tracker": tracker,
        "Shipping Company": shipping_co, "Warehouse": info.get("warehouse", ""),
        "Payment Mode": info.get("payment mode", ""), "Channel": info.get("channel", ""),
    }

    items = []
    for tr in soup.select("#order-items tbody tr[data-id]"):
        cells = tr.children("td")
        row_text = text_of(tr)
        qty = re.search(r"Qty:?\s*(\d+)", row_text)
        sku_text = text_of(cells[1]) if len(cells) > 1 else ""
        items.append({**base,
                      "Sub-Order Internal ID": tr.attr("data-id", ""),
                      "SKU Code": sku_text.split(" - ")[0].strip(),
                      "Qty": int(qty.group(1)) if qty else 1,
                      "Item Status": item_status(row_text)})
    if not items:
        items.append({**base, "Sub-Order Internal ID": order_id, "SKU Code": "", "Qty": 1, "Item Status": ""})

    hist, seen = [], set()
    for table in soup.select("table"):
        first = table.select_one("tr")
        if not first:
            continue
        head = [text_of(c).lower() for c in first.children("th", "td")]
        if head[:2] != ["status", "timestamp"]:
            continue
        for tr in table.select("tr")[1:]:
            c = [text_of(x) for x in tr.children("td", "th")]
            if len(c) >= 2 and c[0] and (c[0], c[1]) not in seen:
                seen.add((c[0], c[1]))
                hist.append({"Internal Order ID": order_id, "Status": c[0], "Timestamp": c[1]})
    return items, hist
