"""Myntra partner portal, pricing side: what the Myntra calculator needs (docs/knowledge/myntra-partner.md). Read only.

* recommendations: incentive anchors and TP (Transfer Price) events per style
* terms: the Rate Cards > Search call: commission, fixed fee with incentive, seller marketing, with their dates
* style / quote: a style's level and the portal's own settlement calculator
* logistics_rate_card: the "Logistics & Other Charges Rate Card" PDF in force (return fee per level)

The approve / opt-in calls change a price and are not here.
"""
from __future__ import annotations

import logging
import re
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta, timezone

from edots.core.http import json_of
from edots.core.retry import retry_call

from .myntra import API, HEADERS, STORE_ID, MyntraPortal, SessionExpired

log = logging.getLogger("bindal.myntra.pricing")

ROOT = API.rsplit("/", 1)[0]
PRICING = f"{ROOT}/pricing"
HEAD = {**HEADERS, "x-myntra-app-name": "partners", "x-myntra-client-id": "partner-portal"}
THREADS = 4                         # what the owner's own scanner used without a refusal
CLEAN_STYLE = 1                     # a style id without an anchor or TP: the plain rate card of a brand and category
RATE_CARD = re.compile(r"logistics\s*&\s*other charges rate card", re.I)
EFFECTIVE = re.compile(r"effective\D*(\d{1,2})\s*(?:st|nd|rd|th)?\s*([a-z]{3})[a-z]*\W*(\d{2,4})", re.I)


class Refused(RuntimeError):
    """The portal understood the question and said no (an unknown style, no such page for the account)."""


class Pricing:
    def __init__(self, portal: MyntraPortal, seller: int, fulfilment: str = "PPMP"):
        self.portal, self.seller, self.fulfilment = portal, seller, fulfilment

    def ask(self, method: str, url: str, **kw):
        """The answer's JSON. A dropped connection, HTTP 5xx / 429 or a page in place of data is asked again."""
        def once():
            r = self.portal.http.request(method, url, headers=HEAD, timeout=90, **kw)
            if r.status_code in (401, 403):
                raise SessionExpired(f"portal answered HTTP {r.status_code}: logged out")
            if r.status_code >= 500 or r.status_code == 429:
                raise ConnectionError(f"HTTP {r.status_code}")
            try:
                data = json_of(r)
            except ValueError:
                raise ConnectionError(f"HTTP {r.status_code} with a page, not data") from None
            if r.status_code >= 400:
                raise Refused(str(data.get("statusMessage") if isinstance(data, dict) else data)[:200])
            return data
        return retry_call(once, tries=5, wait=lambda n: 3 * n, on=(OSError,), log=log, what=url.replace(ROOT, ""))

    def each(self, fn, items) -> list:
        with ThreadPoolExecutor(THREADS) as pool:
            return list(pool.map(fn, items))

    # ---- recommendations

    def recommendations(self, size: int = 100) -> list[dict]:
        """Every recommendation of the account (Pricing > Recommendations), read to the last page."""
        out: list[dict] = []
        for page in range(1000):
            rows = self.ask("POST", f"{PRICING}/fetchRecommendationsFilter",
                            json={"pageIndex": page, "pageSize": size, "tab": "ALL"}).get("data") or []
            out += rows
            if len(rows) < size:
                break
        wrong = {x.get("sellerId") for x in out} - {self.seller, None}
        if wrong:
            raise RuntimeError(f"recommendations are of seller {wrong}, not {self.seller}")
        return out

    # ---- the rate card (Rate Cards > Search)

    def contract(self) -> tuple[str, str]:
        """(contract id, commission model) of the account."""
        rows = self.ask("GET", f"{ROOT}/partners/vendorService/contract/v2/{STORE_ID}/STORE/{self.seller}/B2C_SELLER").get("data") or []
        if not rows:
            raise RuntimeError(f"no Myntra contract for seller {self.seller}")
        cid = str(rows[0]["id"])
        term = self.terms([{"_type": "contractinfo", "_entityId": cid}])[0] or {}
        if not term.get("model"):
            raise RuntimeError(f"no commission model in the contract of seller {self.seller}")
        return cid, term["model"]

    def terms(self, queries: list[dict], batch: int = 50) -> list[dict | None]:
        """The term of each query, in order; None where Myntra has no such term (code 704). Any other refusal is an error."""
        def part(qs):
            got = self.ask("POST", f"{ROOT}/terms/search/v2/bulk", json=qs)
            if not isinstance(got, list) or len(got) != len(qs):
                raise RuntimeError("rate card search: unexpected answer")
            for a in got:
                e = a.get("exception") or {}
                if not a.get("term") and e.get("code") != 704:
                    raise RuntimeError(f"rate card search: {str(e.get('message'))[:200]}")
            return [a.get("term") for a in got]
        return [t for ts in self.each(part, [queries[i:i + batch] for i in range(0, len(queries), batch)]) for t in ts]

    def rate_card(self, combos: list[tuple[str, str, str]], day: date) -> list[dict]:
        """{commission, fixedfee, sellermarketing} terms valid on `day` of each (brand code, article code, gender)."""
        cid, model = self.contract()
        queries = []
        for brand, article, gender in combos:
            base = {"brand": brand, "gender": gender, "articleType": article, "_when": day.isoformat()}
            queries += [{"_type": "commission", "_entityId": STORE_ID, **base, "model": model},
                        {"_type": "fixedfee", "_entityId": STORE_ID, **base},
                        {"_type": "sellermarketing", "_entityId": cid, **base, "agreementType": "ALL",
                         "additionalClassification": "ALL"}]
        got = self.terms(queries)
        return [dict(zip(("commission", "fixedfee", "sellermarketing"), got[i:i + 3])) for i in range(0, len(got), 3)]

    # ---- the settlement calculator

    def style(self, style_id: int) -> dict | None:
        """The style's brand / article codes, level and gender; None when the portal does not know the style."""
        try:
            return self.ask("POST", f"{PRICING}/settlement-pricing/view", json={"styleId": int(style_id)}).get("result")
        except Refused:
            return None

    def _quote(self, kind: str, style: dict, style_id: int, **value) -> dict:
        body = {k: style.get(k) for k in ("brand", "article", "articleTypeName", "gender", "masterCategory", "articleLevel")}

        def once():
            now = datetime.now(timezone.utc)
            got = self.ask("POST", f"{PRICING}/settlement-pricing/calculate/{kind}", json={
                **body, "styleId": int(style_id), "mrp": 100_000, "startTime": f"{now:%Y-%m-%dT%H:%M:%S}.000Z",
                "endTime": f"{now + timedelta(days=180):%Y-%m-%dT%H:%M:%S}.000Z", **value}).get("result") or {}
            split = (got.get("fulfillmentBreakdowns") or {}).get(self.fulfilment)
            if not split:       # now and then an answer without it (MAIN, 8 Dec 2026); asked again it comes
                raise ConnectionError(f"no {self.fulfilment} breakdown for style {style_id}")
            return {**split, "card": got.get("rateCardType") or ""}
        try:
            return retry_call(once, tries=3, wait=lambda n: 2 * n, on=(ConnectionError,), log=log, what=f"{kind} quote")
        except ConnectionError as exc:
            raise Refused(str(exc)) from None

    def settlement_at(self, style: dict, price: float, style_id: int = CLEAN_STYLE) -> dict:
        """The portal's breakdown (gtaFee, commissionPercentage, fixedFee, settlementAmount, ...) of a selling price."""
        return self._quote("CALCULATE_SETTLEMENT_AMOUNT", style, style_id, sellingPrice=price)

    def gt_slabs(self, style: dict, top: int = 3000, step: int = 50) -> list[tuple[int, float]]:
        """GT fee of the style's level: [(from this selling price, fee)], each edge found to the rupee."""
        seen: dict[int, float] = {}

        def fee(price: int) -> float:
            if price not in seen:
                seen[price] = float(self.settlement_at(style, price)["gtaFee"] or 0)
            return seen[price]

        def edges(lo: int, hi: int):
            if fee(lo) == fee(hi):
                return
            a, b = lo, hi
            while b - a > 1:
                mid = (a + b) // 2
                a, b = (mid, b) if fee(mid) == fee(lo) else (a, mid)
            edges(b, hi)

        points = range(100, top + 1, step)
        for lo, hi in zip(points, points[1:]):
            edges(lo, hi)
        out: list[tuple[int, float]] = []
        for price in sorted(seen):
            if not out or out[-1][1] != seen[price]:
                out.append((price if out else 0, seen[price]))
        return out

    # ---- the return fee PDF

    def logistics_rate_card(self, day: date) -> tuple[str, bytes]:
        """(name, PDF) of the Logistics & Other Charges Rate Card in force on `day` (Charges and Policies)."""
        rows = self.ask("GET", f"{ROOT}/partners/rate-cards/ratecard/user", params={"storeId": STORE_ID}).get("data") or []
        card = card_in_force(rows, day)
        r = self.portal.http.get(f"{ROOT}/file-manager/getDownloadUrl", headers=HEAD, params={"url": card["documentURL"]}, timeout=90)
        if r.status_code != 200 or r.content[:4] != b"%PDF":
            raise RuntimeError(f"logistics rate card not downloaded: HTTP {r.status_code}")
        return f"{card['name'].strip()} ({(card.get('description') or '').strip()})", r.content


def card_in_force(rows: list[dict], day: date) -> dict:
    """The newest enabled logistics rate card whose "Effective 1st Nov'26" is not after `day`."""
    found = []
    for x in rows:
        m = EFFECTIVE.search(x.get("description") or "")
        if not (x.get("enabled") and RATE_CARD.search(x.get("name") or "") and m):
            continue
        year = int(m[3]) + (2000 if len(m[3]) == 2 else 0)
        start = datetime.strptime(f"{int(m[1])} {m[2].title()} {year}", "%d %b %Y").date()
        if start <= day:
            found.append((start, x.get("lastModifiedOn") or 0, x))
    if not found:
        raise RuntimeError("no logistics rate card in force on the portal")
    return max(found, key=lambda f: f[:2])[2]
