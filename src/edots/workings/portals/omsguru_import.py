"""OMSGuru's Import Data page: hand it a CSV of one import type. What the import then did is read back by the caller, from
OMSGuru itself (stock: the rack; SKU mapping: the Map SKUs page and the listing export).

The calls come from the owner's browser captures of 3 Dec 2026 (type 2, stock) and 16 Dec 2026 (types 8 and 20, SKU mapping).
"""
from __future__ import annotations

from edots.core import http
from edots.core.html import parse
from edots.portals.omsguru import BASE_URL, OmsGuruClient, OmsGuruError

STOCK, MAP_SKUS, UNMAP_SKUS = "2", "8", "20"


def hidden_fields(form) -> dict[str, str]:
    return {i["name"]: i.attr("value", "") for i in form.select("input[name]") if i.attr("type") == "hidden"}


def check_free(client: OmsGuruClient) -> None:
    """Import Data keeps an uploaded file until its import starts: someone else's must never go with ours."""
    if http.json_of(client.get(f"{BASE_URL}/import_data/upload")):
        raise OmsGuruError("Import Data already holds an uploaded file of someone else: nothing sent")


def send(client: OmsGuruClient, kind: str, name: str, data: bytes, what: str) -> None:
    """Upload the CSV and start its import. Sent once, never again by itself. what: its name in an error ("Stock")."""
    upload = f"{BASE_URL}/import_data/upload"
    check_free(client)
    frame = f"{BASE_URL}/file_upload/file_upload/index/import_data"
    form = parse(client.get(frame).text).select_one("form#fileupload")
    if form is None:
        raise OmsGuruError("Import Data has no upload form - layout changed?")
    r = client.s.post(upload, data=hidden_fields(form), files={"files[]": (name, data, "text/csv")}, timeout=client.timeout,
                      headers={"Referer": frame, "Origin": BASE_URL, "X-Requested-With": "XMLHttpRequest"})
    held = http.json_of(client.get(upload))
    if r.status_code != 200 or len(held) != 1 or held[0].get("error"):
        raise OmsGuruError(f"{what} file not uploaded: HTTP {r.status_code}, {len(held)} files held")
    page = f"{BASE_URL}/import_data"
    token = parse(client.get(page).text).select_one('meta[name="csrf-token"]')
    r = client.s.post(page, data={"id": kind}, timeout=client.timeout,       # the page's own call: its token as a header
                      headers={"Referer": page, "Origin": BASE_URL, "X-Requested-With": "XMLHttpRequest",
                               "X-CSRF-Token": token.attr("content", "") if token is not None else ""})
    form = parse(r.text).select_one("form#ImportDataIndexForm")
    fields = hidden_fields(form) if form is not None else {}
    if fields.get("data[ImportData][id]") != kind:
        raise OmsGuruError(f"Import Data gave no {what.lower()} import form - layout changed?")
    r = client.s.post(page, data=fields, timeout=client.timeout, headers={"Referer": page, "Origin": BASE_URL})
    if r.status_code != 200:
        raise OmsGuruError(f"{what} import not accepted: HTTP {r.status_code}")
