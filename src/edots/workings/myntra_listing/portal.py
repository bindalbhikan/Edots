"""Myntra's listing sheets (Partner Portal > Listings > Add Listing): the lots uploaded, and the upload itself.

From the owner's capture of 11 Dec 2026, read live on every account on 31 Dec 2026. A lot = one uploaded sheet: one brand, one
article type.
"""
from __future__ import annotations

import json
import re
from dataclasses import dataclass, field
from datetime import date, datetime

from ..portals import myntra as mp

API = "https://partnersapi.myntrainfo.com/api/diy-cataloguing"
BUYER_ID = 3974           # Myntra's buying entity, the same on every account (31 Dec 2026)
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
DONE, FAILED, WORKING = "DONE", "FAILED", "IN PROGRESS"


@dataclass(frozen=True)
class Lot:
    id: int
    status: str
    brand: str
    article: str
    products: int
    failed: int
    created: datetime | None
    studio: str = ""
    why: str = ""
    qc: dict = field(default_factory=dict, compare=False)

    @property
    def state(self) -> str:
        """FAILED also when only some of the sheet's styles failed."""
        if "FAIL" in self.status or self.failed:
            return FAILED
        return DONE if self.status.endswith("COMPLETED") else WORKING


def _when(value) -> datetime | None:
    if isinstance(value, (int, float)):
        return datetime.fromtimestamp(value / 1000)
    try:
        t = datetime.fromisoformat(str(value).replace("Z", "+00:00"))
    except ValueError:
        return None
    return t.astimezone().replace(tzinfo=None) if t.tzinfo else t


def reason(row: dict) -> str:
    """Why a lot failed, in Myntra's words: the kinds of its styles' errors, else the sheet's own error."""
    kinds = (row.get("metaData") or {}).get("errorTypeCountMap") or {}
    if kinds:
        return ", ".join(f"{k} ({n})" for k, n in kinds.items())
    text = str((row.get("messageData") or {}).get("errorMessage") or row.get("errorMessage") or "")
    return re.sub(r'\s+', " ", text.replace('\\"', "").replace('"', "")).strip()[:300]


def lot_of(row: dict) -> Lot:
    meta = row.get("metaData") or {}
    return Lot(int(row["id"]), str(row["status"]), str(row.get("brand") or meta.get("brand") or ""), str(meta.get("articleType") or ""),
               int(row.get("productsInside") or meta.get("productCount") or 0), int(meta.get("productFailed") or 0),
               _when(row.get("createdAt")), str(meta.get("studioName") or ""), reason(row), meta.get("qcSummary") or {})


def lots(portal: mp.MyntraPortal, since: date, until: date, size: int = 50) -> list[Lot]:
    """The sheets uploaded in these days, newest first. Raises unless all of them were read."""
    q = {"catalogSource": ["DIY"], "createdOnFrom": f"{since} 00:00:00", "createdOnTo": f"{until} 23:59:59"}    # no answer without it
    out: dict[int, Lot] = {}
    while True:
        data = portal._call("GET", f"{API}/v2/getTaskStatus", params={
            "sortBy": "id", "sortOrder": "desc", "start": len(out), "fetchSize": size, "q": json.dumps(q, separators=(",", ":"))})
        rows, before = data.get("data") or [], len(out)
        out.update((x.id, x) for x in map(lot_of, rows))
        total = int((data.get("status") or {}).get("totalCount") or 0)
        if len(out) >= total or len(out) == before:
            break
    if len(out) < total:
        raise RuntimeError(f"Myntra listing sheets: read {len(out)} of {total}")
    return list(out.values())


def article_types(portal: mp.MyntraPortal) -> set[str]:
    return {str(r["label"]) for r in portal._call("GET", f"{API}/getAllArticleTypes").get("data") or []}


def brands(portal: mp.MyntraPortal) -> set[str]:
    """The brands this account may list. The answer is a bare list, so it is read without _call's status check."""
    r = portal.http.get(f"{API}/v2/partnerBrands", params={"storeId": mp.STORE_ID, "buyerId": BUYER_ID}, headers=mp.HEADERS, timeout=portal.timeout)
    rows = r.json() if r.status_code == 200 else None
    if not isinstance(rows, list) or not rows:
        raise RuntimeError(f"Myntra gave no brand list: HTTP {r.status_code}")
    return {str(x["label"]) for x in rows}


def upload(portal: mp.MyntraPortal, name: str, data: bytes, brand: str, article: str, studio: str) -> int:
    """Send one sheet; its lot number. Sent once: PortalUnsure when Myntra may have taken it without saying so."""
    from curl_cffi import CurlMime
    form = CurlMime()
    form.addpart(name="file", filename=name, content_type=XLSX, data=data)
    for key, value in (("buyerId", str(BUYER_ID)), ("brand", brand), ("articleType", article), ("studioName", studio), ("source", "diy")):
        form.addpart(name=key, data=value.encode("utf-8"))
    try:
        got = portal._call("POST", f"{API}/v2/attributeSheet/upload", multipart=form)
    finally:
        form.close()
    return int(got["data"]["id"])
