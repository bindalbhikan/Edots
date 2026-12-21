"""OMSGuru order list lines: units per order date and channel, status, SLA, AWB, SKUs.

Read from the order list pages (every warehouse, every channel), which give the same numbers as
OMSGuru's order export: one row per sub-order line with its Qty.
"""
from __future__ import annotations

import json
import logging
import re
import time
from collections import Counter
from datetime import date, datetime, timedelta

from ..core.html import parse

from .omsguru import BASE_URL, OmsGuruClient, sla_column, text_of

log = logging.getLogger(__name__)

ORDER_DATE_RE = re.compile(r"Order Date\s+(\d{2}/\w{3}/\d{4} \d{2}:\d{2} [AP]M)")
SLA_RE = re.compile(r"([A-Z][a-z]+ \d{1,2}, \d{4} \d{1,2}:\d{2}:\d{2} [AP]M)")
# the line's pack log batch and its time, in the SKU cell: "Batch 2026-12-06-1 2026-12-06 09:25:06 AM"
BATCH_RE = re.compile(r"Batch\s+\S+\s+(\d{4}-\d{2}-\d{2} \d{1,2}:\d{2}:\d{2} [AP]M)")
# The order list stops after ~10 pages (~3,000 lines) whatever the filter: a window that comes
# back near it is read again in two halves.
LIST_CAP = 2500
CANCELLED = re.compile(r"^\s*(cancelled|cancelled before shipping|removed before shipping)\s*$", re.I)
OPEN = {"new", "pending", "processing", "packed"}      # not ready to ship yet


def channel_names(client: OmsGuruClient) -> dict[str, str]:
    html = client.get(f"{BASE_URL}/orders").text
    m = re.search(r'"channel_company_id":\{"type":"preFilled".*?"dataOptions":(\{.*?\})', html)
    if not m:
        raise RuntimeError("OMSGuru channel list not found on the orders page")
    return json.loads(m.group(1))


def channel_id(link) -> str:
    """The channel id of an order line's channel link ("" when the line has none). A link in another
    shape stops the read with a clear error: a line put under no channel would count wrong."""
    if not link:
        return ""
    m = re.search(r"edit/(\d+)", str(link.attr("href") or ""))
    if not m:
        raise RuntimeError(f"OMSGuru order list: channel link {str(link.attr('href'))[:80]!r} has no channel id "
                           "(page layout changed?)")
    return m.group(1)


def _row(tr, sla_col: int) -> dict | None:
    """One order list line: day, time, channel id, order id, units, status, AWB, [(SKU, qty)],
    order value (the line's Total, Rs), SLA, packed (the Pack Log batch time); None for others."""
    tds = tr.children("td")
    if len(tds) <= max(sla_col, 6):
        return None
    m = ORDER_DATE_RE.search(text_of(tds[2]))
    if not m:
        return {}
    ordered = datetime.strptime(m.group(1), "%d/%b/%Y %I:%M %p")
    ch = tr.select_one('a[href*="channel_companies/edit/"]')
    order = re.search(r"OrderID\s+(\S+)", text_of(tds[1]))
    sla = SLA_RE.search(text_of(tds[sla_col]))
    awb = re.search(r"AWB\s+(\S+)", text_of(tds[5]))
    skus = [(s.upper(), int(q)) for s, q in re.findall(r"SkuCode\s+(\S+).*?Qty\s+(\d+)", text_of(tds[3]))]
    batch = BATCH_RE.search(text_of(tds[3]))
    total = re.search(r"Total\s+([\d,]+(?:\.\d+)?)", text_of(tds[2]))
    return {"day": ordered.date(), "ordered": ordered,
            "channel": channel_id(ch),
            "order": order.group(1) if order else "",
            "qty": sum(int(q) for q in re.findall(r"Qty\s+(\d+)", text_of(tds[3]))) or 1,
            "status": text_of(tds[4]), "awb": awb.group(1).upper() if awb else "", "skus": skus,
            "value": float(total.group(1).replace(",", "")) if total else 0.0,
            "sla": datetime.strptime(sla.group(1), "%B %d, %Y %I:%M:%S %p") if sla else None,
            "packed": datetime.strptime(batch.group(1), "%Y-%m-%d %I:%M:%S %p") if batch else None}


def _read_window(client: OmsGuruClient, start: datetime, end: datetime, max_pages: int,
                 channel_ids: list[str] | None = None) -> tuple[list[dict], int]:
    """(order lines with an order date, lines read) of one window; every channel unless named."""
    flt = client.order_filter(start, end, channel_ids)
    out, rows = [], 0
    for page in range(1, max_pages + 1):
        url = client.list_page_url(flt, page)
        soup = parse(client.get(url).text)
        table = soup.select_one("#order-table")
        if table is None:
            raise RuntimeError(f"Orders table not found on {url}")
        added = 0
        trs = table.select("tbody > tr")
        sla_col = sla_column(table) if trs else 0
        for tr in trs:
            r = _row(tr, sla_col)
            if r is None:
                continue
            added += 1
            if r:
                out.append(r)
        rows += added
        if added == 0 or not soup.select_one(f'a[href*="page:{page + 1}"]'):
            break
        time.sleep(client.delay)
    return out, rows


def _key(r: dict) -> tuple:
    return r["order"], r["ordered"], r["status"], r["awb"], tuple(r["skus"])


def order_lines(client: OmsGuruClient, days: list[date], max_pages: int = 80) -> tuple[list[dict], dict[str, str]]:
    """(every order list line ordered on one of `days`, {channel id: name}), every warehouse.
    Each day is its own window (the days need not follow each other); a window near the list's
    limit is read again in two halves."""
    lines: list[dict] = []
    names: dict[str, str] = {}
    wanted = set(days)
    for wh in list(client.warehouses()) or [None]:
        if wh:
            client.set_warehouse(wh)
        if not names:
            names = channel_names(client)
        todo = [(datetime.combine(d, datetime.min.time()), datetime.combine(d + timedelta(days=1), datetime.min.time()))
                for d in sorted(wanted)]
        rows, seen = 0, set()
        while todo:
            a, b = todo.pop(0)
            got, n = _read_window(client, a, b, max_pages)
            if n >= LIST_CAP and b - a > timedelta(hours=1):
                mid = a + (b - a) / 2
                log.info("%d lines %s..%s, near the list limit: read in two halves", n, a, b)
                todo[:0] = [(a, mid), (mid, b)]
                continue
            # two halves share the minute they meet at: a line read in an earlier window is not counted twice.
            # Inside one window two equal lines are real (the same SKU twice), so they stay.
            mine = [(r, _key(r)) for r in got if r["day"] in wanted]
            lines += [r for r, key in mine if key not in seen]
            seen.update(key for _, key in mine)
            rows += n
        log.info("OMSGuru warehouse %s: %d order lines read", wh or "current", rows)
    return lines, names


def order_lines_range(client: OmsGuruClient, first: date, last: date, channel_ids: list[str],
                      max_pages: int = 80) -> list[dict]:
    """The order lines of some channels ordered first..last, every warehouse, in one window: far fewer
    requests than a day at a time when those channels are small. Near the list's limit it is halved."""
    lines: list[dict] = []
    for wh in list(client.warehouses()) or [None]:
        if wh:
            client.set_warehouse(wh)
        todo = [(datetime.combine(first, datetime.min.time()),
                 datetime.combine(last + timedelta(days=1), datetime.min.time()))]
        seen = set()
        while todo:
            a, b = todo.pop(0)
            got, n = _read_window(client, a, b, max_pages, channel_ids)
            if n >= LIST_CAP and b - a > timedelta(hours=1):
                mid = a + (b - a) / 2
                todo[:0] = [(a, mid), (mid, b)]
                continue
            mine = [(r, _key(r)) for r in got if first <= r["day"] <= last]
            lines += [r for r, key in mine if key not in seen]      # halves share the minute they meet at
            seen.update(key for _, key in mine)
    return lines


def units_by_channel(client: OmsGuruClient, days: list[date], max_pages: int = 80):
    """(Counter[(day, channel id)] of units, Counter[(day, channel id)] of cancelled units,
    {channel id: name}) for the order dates in `days`, every warehouse."""
    lines, names = order_lines(client, days, max_pages)
    gross: Counter = Counter()
    cancel: Counter = Counter()
    for r in lines:
        gross[(r["day"], r["channel"])] += r["qty"]
        if CANCELLED.match(r["status"]):
            cancel[(r["day"], r["channel"])] += r["qty"]
    return gross, cancel, names


def at_risk(lines: list[dict], now: datetime) -> list[dict]:
    """Open lines whose SLA is today or earlier, overdue first, then by SLA."""
    end = datetime.combine(now.date(), datetime.max.time())
    out = [r for r in lines if r["status"].strip().lower() in OPEN and r["sla"] and r["sla"] <= end]
    return sorted(out, key=lambda r: (r["sla"] >= now, r["sla"], r["channel"]))
