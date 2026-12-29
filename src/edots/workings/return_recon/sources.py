"""Where the return reconciliation reads each side from. Nothing is asked of Myntra, AJIO or Flipkart here: the 9 AM reports batch
and the SPF masters did that already.

    grn_register      every piece the warehouse booked in: the ERP's GRN lines with OMSGuru's order and return AWB, from
                      ERP TO OMSGURU RETURN.xlsx (8 PM)
    flipkart          the Returns report: the 9 AM batch's 90 days and the months saved in PORTAL REPORTS
    ajio, myntra      the SPF masters' delivered sheets, with what they already found and their tickets
    myntra_exim       the account the SPF master does not have: its returns + return delivery jobs of the 9 AM batch
    other_channels    every other OMSGuru channel (Meesho, Nykaa, Amazon, Snapdeal ...): no portal report, so OMSGuru's open
                      returns whose courier says they were delivered back
"""
from __future__ import annotations

import logging
import re
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..core.tables import clean_id, pclean_id, pcol, read_excel_text, read_text_csv
from .recon import Register, Return, clean_awb, order_key, order_of_item

log = logging.getLogger("bindal.return_recon")

FLIPKART, AJIO, EXIM = "Flipkart", "AJIO", "Myntra EXIM"
STALE_HOURS = 48                    # a master or register not written for two days is not today's truth
# GRN lines with no id that are no customer's return: stock back from a portal's own warehouse, and pieces altered or washed
NOT_A_RETURN = re.compile(r"\b(SJIT|FBF|ALTER|WASHING)\b")


class Stale(RuntimeError):
    """The file is there but its working has not refreshed it."""


def to_date(value, *formats: str) -> date | None:
    """A cell's day; empty, unreadable and Myntra's 1970 "no date" are None."""
    if isinstance(value, datetime):
        value = value.date()
    if not isinstance(value, date):
        text = str(value or "").strip()
        for fmt in formats or ("%Y-%m-%d",):
            try:
                value = datetime.strptime(text[:10], fmt).date()
                break
            except ValueError:
                continue
        else:
            return None
    return value if value.year > 1970 else None


def number(value) -> float | None:
    try:
        return float(str(value).replace(",", "")) if value not in (None, "") else None
    except ValueError:
        return None


def fresh(name: str, modified: str | None, now: datetime) -> None:
    """Raises Stale when a Drive file (modifiedTime, UTC) is older than STALE_HOURS."""
    if not modified:
        raise Stale(f"{name}: Drive gives no time for it")
    at = datetime.fromisoformat(modified.replace("Z", "+00:00"))
    if now.astimezone() - at > timedelta(hours=STALE_HOURS):
        raise Stale(f"{name} was last written {at.astimezone():%d %b %H:%M}")


# ------------------------------------------------------------------ what the warehouse booked in

def batch_day(remark: str) -> date | None:
    """The day in the ERP's remark, when the courier brought the batch: "FL AJIO MEESHO RTN 19-12-2026", "MYNTRA TLPL RTN - 21-07-26"."""
    m = re.search(r"(\d{1,2})-(\d{1,2})-(20)?(\d\d)\b", remark)
    try:
        return date(2000 + int(m.group(4)), int(m.group(2)), int(m.group(1))) if m else None
    except ValueError:
        return None


def grn_register(path: Path) -> tuple[Register, date]:
    """(the pieces booked in, the first GRN day): a return delivered before that day cannot be checked against it."""
    from ..erp_oms_return.pipeline import SHEET
    df = read_excel_text(path, SHEET)
    need = {"GRN DATE", "FWD AWB", "RT AWB", "ORDER ID", "SKU", "QTY"}
    if need - set(df.columns):
        raise RuntimeError(f"{path.name}: columns missing {sorted(need - set(df.columns))}")
    reg, first = Register(), None
    for d in df.iter_rows(named=True):
        day = to_date(d["GRN DATE"])
        first = min(first or day, day) if day else first
        remark, item = str(d.get("ERP REMARK") or "").upper(), d.get("ITEM ID") or ""
        if NOT_A_RETURN.search(remark) and not any((clean_awb(d["FWD AWB"]), clean_awb(d["RT AWB"]), order_key(d["ORDER ID"]), order_of_item(item))):
            continue
        reg.add((d["FWD AWB"], d["RT AWB"]), d["ORDER ID"] or "", d["SKU"] or "", int(number(d["QTY"]) or 1), day, item, batch_day(remark))
    if first is None:
        raise RuntimeError(f"{path.name} has no GRN line")
    return reg, first


# ------------------------------------------------------------------ Flipkart

def our_skus(dest: Path) -> dict[str, str]:
    """A listing's SKU on a portal -> our own (MasterSheet), which the ERP books pieces by: a design listed again under a new name
    keeps its first one there."""
    from ..core import master_sheet
    text = lambda c: pl.col(c).cast(pl.Utf8).str.strip_chars().str.to_uppercase()  # noqa: E731
    df = master_sheet.load(dest).select(a=text("Channel Listing SKU Code"), b=text("FINAL SKU"))
    return dict(df.filter((pl.col("a") != "") & (pl.col("b") != "")).unique("a", keep="first", maintain_order=True).iter_rows())


def flipkart(files: list[Path], values: dict[tuple[str, str], float] | None = None,
             ours: dict[str, str] | None = None) -> tuple[list[Return], set]:
    """(returns Flipkart completed to our own warehouse, the keys of every line read). files: oldest first, a later file's line
    wins. FBF returns go to Flipkart's warehouse and are left out; a cancelled return never left the customer."""
    frames = [read_excel_text(f, "Returns") for f in files]
    if not frames:
        raise RuntimeError("no Flipkart Returns report saved")
    df = pl.concat(frames, how="diagonal_relaxed").unique(["return_id", "order_item_id"], keep="last", maintain_order=True)
    out, seen = [], set()
    for d in df.iter_rows(named=True):
        item = str(d["order_item_id"] or "").strip()
        sku = re.sub(r"^SKU:", "", str(d["sku"] or "").strip())
        order = order_key(item) + "00"                         # every order id of the ERP's and OMSGuru's sheets ends in 00
        r = Return(FLIPKART, order=order, item=item, return_id=str(d["return_id"] or "").strip(), sku=sku, ours=(ours or {}).get(sku.upper(), ""),
                   qty=int(number(d["quantity"]) or 1), return_awb=clean_awb(d["reverse_logistics_tracking_id"]),
                   kind="RTO" if d["return_type"] == "courier_return" else "Customer return",
                   delivered=to_date(d["return_completion_date"], "%d/%m/%Y", "%Y-%m-%d"), source="Flipkart Returns report",
                   lost=str(d.get("return_completion_type") or "").lower() == "lost")
        seen.add(r.key)
        if d["fulfilment_type"] == "FBF" or str(d["return_status"]).lower() != "completed":
            continue
        # OMSGURU REPORT names the piece by our own SKU
        r.value = next((v for s in (r.ours, sku_tail(sku)) if s and (v := (values or {}).get((order_key(order), s))) is not None), None)
        out.append(r)
    return out, seen


def sku_tail(sku: str) -> str:
    """A Flipkart SKU without its brand prefix, as OMSGuru writes it (FSH-COORD-LQ-B12-S: COORD-LQ-B12-S)."""
    return re.sub(r"^[A-Z]+-", "", sku.upper(), count=1)


def flipkart_values(files: list[Path]) -> dict[tuple[str, str], float]:
    """(order, SKU) -> the sale value of one piece, from the saved OMSGURU REPORT months."""
    out = {}
    for f in files:
        for d in read_excel_text(f).iter_rows(named=True):
            value, qty = number(d["VALUE"]), number(d["QTY"]) or 1
            if value:
                out[(order_key(d["ORDER"]), str(d["SKU"] or "").upper())] = value / qty
    return out


def flipkart_claims(files: list[Path]) -> dict[tuple[str, str], list[float]]:
    """(order, SKU) -> the claims Flipkart has paid for it: CLAIM RECEIVED of its ORDERS MASTER files (the settlements' Protection Fund).
    Less than CLAIM_SHARE of the sale value is a fee given back, no claim (the payment reconciliation's rule)."""
    from ..payment_recon.recon import CLAIM_SHARE
    out: dict[tuple[str, str], list[float]] = {}
    for f in files:
        for d in read_excel_text(f, "ORDERS").iter_rows(named=True):
            got, value = number(d["CLAIM RECEIVED"]), number(d["SALE VALUE"])
            if got and value and got >= CLAIM_SHARE * value:
                out.setdefault((order_key(d["ORDER ID"]), str(d["SKU"] or "").upper()), []).append(got)
    return out


# ------------------------------------------------------------------ AJIO and Myntra: the SPF masters

def nothing_to_book(status: str, by_hand: str) -> bool:
    """A return a master calls received that has no parcel to book in: its pickup was never done, or its GRN is what the master found."""
    words = f"{status} {by_hand}".upper()
    return "NOT PICK" in words or "PICKUP NOT DONE" in words or "RECEIVED ERP" in words


def ajio(path: Path, notes: list[str] | None = None) -> list[Return]:
    """The RETURN DELIVERED sheet of AJIO MASTER.xlsx. An RTO the courier never took from us is left out and named in notes: AJIO marks it
    delivered back, but no parcel ever left."""
    from ..ajio_spf.claims import is_received, never_left
    out, stayed = [], []
    for d in read_excel_text(path, "RETURN DELIVERED").iter_rows(named=True):
        if never_left(d) and not is_received(d):
            stayed.append(str(d["Cust Order No"] or ""))
            continue
        ticket = str(d["TICKET ID"] or "").strip()
        qty = max(1, int(number(d["Return QTY"]) or 1))
        out.append(Return(
            AJIO, order=str(d["Cust Order No"] or ""), item=f"{d['RETURN ORDER NUMBER']} {d['JioCode']}",
            return_id=f"{d['RETURN ORDER NUMBER']} {d['JioCode']}", sku=str(d["SELLER SKU"] or ""), qty=qty,
            return_awb=clean_awb(d["Return AWB No"]), forward_awb=clean_awb(d["FWD AWB"]),
            kind="RTO" if d["Return Type"] == "RTO" else "Customer return",
            delivered=to_date(d["Return Delivered Date"]) or to_date(d["Delivery Challan Date"]),
            value=number(d["FWD B2B Invoice Amt"]), ticket=ticket if ticket.isdigit() else "",
            ticket_status=str(d["STATUS"] or ""), source="AJIO SPF master", received=is_received(d),
            settled=nothing_to_book(str(d["OMSGURU STATUS"] or ""), str(d["MANUAL RETURN STATUS"] or ""))))
    if stayed and notes is not None:
        some = ", ".join(sorted(set(stayed))[:5])
        notes.append(f"AJIO: {len(stayed)} return{'s are' if len(stayed) > 1 else ' is'} not listed, the courier never took the parcel from us ({some}): "
                     "look for it in the warehouse")
    return out


def master_rows(path: Path, sheet: str):
    """The return lines of a sheet of MYNTRA SPF MASTER.xlsx, as dicts (its headers are below a band of totals)."""
    rows = read_excel_text(path, sheet, header=None).iter_rows()
    head = next((list(r) for _, r in zip(range(10), rows) if "order_line_id" in r), None)
    if head is None:
        raise RuntimeError(f"{path.name}: no header row on sheet {sheet}")
    yield from (d for values in rows if (d := dict(zip(head, values))).get("order_line_id"))


def myntra(path: Path) -> list[Return]:
    """The account sheets of MYNTRA SPF MASTER.xlsx (they hold only what Myntra marks delivered). SJIT and FBM orders go to
    Myntra's own warehouses and are left out, as in the master."""
    from ..core.tables import sheet_names
    from ..myntra_spf.pipeline import ACCOUNTS, final_status, not_worked
    out, have = [], sheet_names(path)
    for account in ACCOUNTS:
        if account not in have:
            continue
        for d in master_rows(path, account):
            if not_worked(d):
                continue
            state = final_status(d)
            out.append(Return(
                f"Myntra {account}", order=str(d.get("STORE ORDER ID") or ""), item=clean_id(d["order_line_id"]),
                return_id=clean_id(d.get("return_id")) or clean_id(d["order_line_id"]), return_awb=clean_awb(clean_id(d.get("return_tracking_number"))),
                forward_awb=clean_awb(clean_id(d.get("forward_tracking_number"))),
                kind="RTO" if str(d.get("type") or "").upper() == "RTO" else "Customer return",
                delivered=to_date(d.get("deliver_to_seller_date")), value=number(d.get("ORDER AMOUNT")),
                ticket=clean_id(d.get("TICKET ID")), ticket_status=str(d.get("STATUS") or ""), source="Myntra SPF master",
                # paid or accepted as a claim: settled, nothing to look for
                received=state in ("Return Received", "SPF Paid", "SPF Accepted"),
                settled=state != "Return Received" or nothing_to_book(str(d.get("OMSGURU STATUS") or ""), str(d.get("MANUAL RETURN STATUS") or ""))))
    return out


def myntra_exim_rows(returns: pl.DataFrame, delivery: pl.DataFrame) -> list[Return]:
    """EXIM's returns report with the day of its return delivery report, one line per order line."""
    def pick(df, *names):
        return df.select(pclean_id(pcol(df, "order_line_id")).alias("line"), *[pcol(df, n).alias(n) for n in names])
    day = (pick(delivery, "deliver_to_seller_date").drop_nulls("line")
           .group_by("line", maintain_order=True).agg(pl.col("deliver_to_seller_date").drop_nulls().last()))
    names = ("model", "return_id", "seller_sku_code", "quantity", "type", "status", "forward_tracking_number", "return_tracking_number",
             "seller_order_id")
    df = pick(returns, *names).drop_nulls("line").unique("line", keep="last", maintain_order=True).join(
        day, on="line", how="left", maintain_order="left")
    out = []
    for d in df.iter_rows(named=True):
        delivered = to_date(d["deliver_to_seller_date"])
        if str(d["model"] or "PPMP").upper() != "PPMP" or not (delivered or "DELIVERED" in str(d["status"] or "").upper()):
            continue
        out.append(Return(EXIM, order=d["seller_order_id"] or "", item=d["line"], return_id=clean_id(d["return_id"]) or d["line"],
                          sku=d["seller_sku_code"] or "", qty=int(number(d["quantity"]) or 1),
                          return_awb=clean_awb(clean_id(d["return_tracking_number"])),
                          forward_awb=clean_awb(clean_id(d["forward_tracking_number"])),
                          kind="RTO" if d["type"] == "RTO" else "Customer return", delivered=delivered,
                          source="Myntra returns report"))
    return out


def myntra_exim(today: date) -> list[Return]:
    """Read from the jobs the 9 AM batch made on the portal; a job it did not make is not asked for here."""
    from ..core import clients
    from ..myntra_reports.pipeline import REPORTS
    from ..portals import myntra as mp
    portal = clients.myntra("EXIM")
    jobs, last = portal.jobs(100), today - timedelta(days=1)
    frames = []
    for label in ("Returns", "Return Delivery"):
        job = mp.covering_job(jobs, REPORTS[label], last, last)
        if job is None:
            raise RuntimeError(f"no {label} report up to {last:%d %b} on the portal")
        frames.append(read_text_csv(portal.download(job)[1]))
    clients.myntra_done(portal, "EXIM")
    return myntra_exim_rows(*frames)


# ------------------------------------------------------------------ the channels with no portal report

OPEN_RETURNS = ("return init", "cancel init")           # on its way back, not received in OMSGuru
BACK_AT_ORIGIN = re.compile(r"\brto[ _-]*deliver|\brvp[ _-]*deliver|deliver\w*\s+(back\s+)?to\s+(origin|shipper|seller)", re.I)


def came_back(result, own_awb: bool) -> bool | None:
    """Whether the courier says the parcel was delivered back to us; None when it does not know the AWB. own_awb: the AWB is the
    return's own. On the forward AWB "delivered" is the customer's delivery, so only a return to origin counts there."""
    from ..awb_tracker import models as m
    if result is None or not result.ok or result.status in (m.NOT_FOUND, m.UNKNOWN):
        return None
    if result.status == m.RETURN_DELIVERED:
        return True
    if result.status == m.DELIVERED:
        return own_awb
    return result.status == m.RTO and bool(BACK_AT_ORIGIN.search(f"{result.status_raw} {result.status_detail}"))


def other_channel_ids(names: dict[str, str]) -> dict[str, str]:
    """{channel id: its name as the seller calls it} of the channels with no source of their own here."""
    from edots.core.config import channel_line

    from ..sale.oms_sales import block_for, portal_of
    own = {"MYNTRA", "FLIPKART", "AJIO B2C"}
    return {cid: channel_line(name) for cid, name in names.items() if cid and name and portal_of(block_for(name)) not in own}


def order_page(client, awb: str, order: str) -> tuple[str, str]:
    """(the return AWB, the courier) of an order's page in OMSGuru; "" when OMSGuru does not know the order or its page was not read."""
    from ..erp_oms_return.accept import read_order
    from ..portals.omsguru_returns import parse_order_page
    try:
        ids = (client.search(awb) if awb else None) or client.search(order, "order")
        if not ids:
            return "", ""
        html, _, back = read_order(client, ids[0])
        return clean_awb(back), parse_order_page(html)[1]["carrier"]
    except Exception as exc:  # noqa: BLE001 - one order never stops the rest; it is counted as not known
        log.warning("order page not read: %s", type(exc).__name__)
        return "", ""


def other_channels(client, today: date, window: int, notes: list[str]) -> list[Return]:
    """OMSGuru's open returns of those channels, ordered in the last `window` days, whose courier says they are back."""
    from edots.portals.omsguru_orders import channel_names, order_lines_range

    from ..awb_tracker.registry import project_registry
    from ..awb_tracker.runner import Job, track_all
    houses = list(client.warehouses())
    if houses:
        client.set_warehouse(houses[0])                 # the channel list needs a warehouse chosen
    names = other_channel_ids(channel_names(client))
    if not names:
        return []
    lines = [x for x in order_lines_range(client, today - timedelta(days=window), today, list(names))
             if x["status"].strip().lower() in OPEN_RETURNS]
    log.info("%d open returns on %d other channels", len(lines), len(names))

    with ThreadPoolExecutor(max_workers=4) as pool:
        found = list(pool.map(lambda line: (line, *order_page(client, line["awb"], line["order"])), lines))
    jobs = {}
    for line, awb, courier in found:
        awb = awb or (line["awb"] if line["status"].strip().lower() == "cancel init" else "")
        if awb:
            jobs[awb] = Job(awb, courier)
    results = {r.awb.upper(): r for r in track_all(list(jobs.values()), project_registry(), progress=False)} if jobs else {}
    out, unknown = [], 0
    for line, awb, _ in found:
        rto = line["status"].strip().lower() == "cancel init"
        used = awb or (line["awb"] if rto else "")
        back = came_back(results.get(used), own_awb=bool(awb) and awb != line["awb"])
        if back is None:
            unknown += 1
        if not back:
            continue
        track = results[used]
        skus = line["skus"] or [("", line["qty"])]
        for sku, qty in skus:
            out.append(Return(names[line["channel"]], order=line["order"], item=f"{line['order']} {sku}".strip(), sku=sku, qty=qty,
                              return_awb=awb, forward_awb=line["awb"], kind="RTO" if rto else "Customer return",
                              delivered=to_date(track.delivered_on or track.last_update),
                              value=line["value"] if len(skus) == 1 and line["value"] else None,
                              source="OMSGuru open return, courier says delivered"))
    if unknown:
        notes.append(f"Other channels: {unknown} of {len(lines)} open returns have no return AWB or their courier does not know "
                     "it, so whether they came back is not known")
    return out
