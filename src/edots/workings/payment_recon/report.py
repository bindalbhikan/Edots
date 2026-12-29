"""The payment reconciliation workbook of one portal, made with its business report (business_report.pipeline.run):
"<PORTAL> PAYMENT RECON <FIRST MON-YY> TO <LAST MON-YY>.xlsx" in Drive AGENT WORK/<PORTAL>/PAYMENT RECON (the
portal's older one goes to the trash). Two sheets, each a heading row and the data under it (owner, 12 Dec 2026: no
notes or comment rows in a sheet):

  SUMMARY       one row per order month and a TOTAL row (recon.summary)
  PROBLEM LIST  one row per order line paid short, not paid, charged too much, paid too much or not dispatched (recon.problem_list)

Beside it "<PORTAL> PAYMENT CLAIM <FIRST MON-YY> TO <LAST MON-YY>.xlsx", one sheet CLAIM: only the lines to ask the portal for,
with the amount of each (recon.claim_list). Myntra and Flipkart take a claim only for some days after the settlement: the last date of
each is given, and those past it are on a second sheet, TOO LATE. Nothing is sent to a portal. The dashboard's Payments page gets the same
figures (dash.py).

Rules: recon.py.
"""
from __future__ import annotations

import logging
from collections.abc import Iterator
from datetime import date
from pathlib import Path

import polars as pl

from ..core import dashboard, telegram
from ..core.drive import API, agent_folder, spf_master
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from . import dash, recon

log = logging.getLogger("bindal.payment_recon")

FOLDER = "PAYMENT RECON"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
SPF_MASTER = "MYNTRA SPF MASTER.xlsx"
AJIO_MASTER = "AJIO MASTER.xlsx"
TOLERANCE_NOTE = 1.0
AJIO_SHEETS = ("RETURN DELIVERED", "Sheet1", "RETURN IN TRANSIT")   # ajio_spf.claims.read_sheet: Sheet1 before 31 Oct 2026


def file_name(rep, kind: str = "RECON") -> str:
    m0, m1 = rep.raw["ORDER MONTH"].min(), rep.raw["ORDER MONTH"].max()
    return f"{rep.portal} PAYMENT {kind} {m0:%b-%y} TO {m1:%b-%y}".upper() + ".xlsx"


def write(rec: recon.Recon, path: Path) -> Path:
    s, p = recon.summary(rec), recon.problem_list(rec)
    return write_sheets(path, [("SUMMARY", s.columns, s.rows()), ("PROBLEM LIST", p.columns, p.rows())],
                        header_format=ACCENT2_HEADER, freeze=True, auto_width=True, autofilter=True)


def write_claims(rec: recon.Recon, path: Path) -> Path:
    sheets = [("CLAIM", recon.claim_list(rec))]
    if recon.claim_days(rec.portal) is not None:
        sheets.append(("TOO LATE", recon.claim_list(rec, rec.too_late)))
    return write_sheets(path, [(name, c.columns, c.rows()) for name, c in sheets], header_format=ACCENT2_HEADER, freeze=True, auto_width=True, autofilter=True)


def upload(path: Path, portal: str, kind: str = "RECON") -> str:
    """The file to the portal's PAYMENT RECON folder, its older one of the same kind to the trash; the file's Drive id."""
    folder = agent_folder(portal, FOLDER, create=True)
    file_id = folder.put(path, XLSX)
    for name, meta in folder.children().items():
        if name.startswith(f"{portal} PAYMENT {kind} ") and name != path.name:
            r = folder.http.patch(f"{API}/{meta['id']}", params={"supportsAllDrives": "true"}, json={"trashed": True}, timeout=60)
            folder._check(r, f"trash of {name}")
            log.info("Older %s moved to the trash", name)
    return file_id


def line_id(v) -> str:
    text = str(v).strip() if v is not None else ""
    return text[:-2] if text.endswith(".0") else text


def myntra_master_rows(path: Path) -> Iterator[tuple[str, dict]]:
    """(order line id, row) of every sheet of a Myntra SPF master with an order_line_id heading (the account sheets and the
    in-transit ones)."""
    from python_calamine import CalamineWorkbook
    wb = CalamineWorkbook.from_path(str(path))
    for name in wb.sheet_names:
        rows = iter(wb.get_sheet_by_name(name).to_python(skip_empty_area=False))
        head: list[str] = []
        for probe in rows:
            head = [str(h).strip() if h is not None else "" for h in probe]
            if "order_line_id" in head:
                break
        if "order_line_id" not in head:
            continue
        for values in rows:
            r = dict(zip(head, values))
            if key := line_id(r.get("order_line_id")):
                yield key, r


def back_of(path: Path) -> dict[str, str]:
    """order line id -> the SPF master's FINAL RETURN STATUS (myntra_spf.pipeline.final_status)."""
    from ..myntra_spf.pipeline import final_status
    return {key: final_status(r) for key, r in myntra_master_rows(path)}


def myntra_back(out_dir: Path) -> dict[str, str] | None:
    """The Myntra SPF master's return results, None when it cannot be read (then no line is called not received)."""
    try:
        path = spf_master(SPF_MASTER).download(out_dir / SPF_MASTER)
        return back_of(path)
    except Exception:  # noqa: BLE001 - the recon goes on without it, and says so
        log.exception("Myntra SPF master not read: no return is called not received")
        return None


def ajio_master_rows(path: Path) -> Iterator[tuple[str, dict]]:
    """("Cust Order No|Seller SKU", row) of the AJIO SPF master's return sheets; the row's SHEET says which one."""
    from python_calamine import CalamineWorkbook

    from ..ajio_spf.claims import txt
    wb = CalamineWorkbook.from_path(str(path))
    for name in AJIO_SHEETS:
        if name not in wb.sheet_names:
            continue
        rows = iter(wb.get_sheet_by_name(name).to_python(skip_empty_area=False))
        head = [str(h).strip() if h is not None else "" for h in next(rows, ())]
        if "Cust Order No" not in head or "SELLER SKU" not in head:
            continue
        for values in rows:
            r = dict(zip(head, values))
            order, sku = txt(r.get("Cust Order No")), txt(r.get("SELLER SKU"))
            if order and sku:
                yield f"{order}|{sku}", {**r, "SHEET": name}


def ajio_result(r: dict) -> str:
    """The AJIO SPF master's return result of a row, by the SPF bot's own rules (ajio_spf.claims): "Return Received"
    (is_received), "Not Picked Up" (the courier never picked it up from the customer, or the pickup was cancelled, and AJIO took no money
    back: nothing for it to pay), "Claim Raised" (not back, and the SPF bot or the team already raised its ticket: no new claim to raise) or ""
    (on its way or lost: not back, no ticket)."""
    from ..ajio_spf.claims import comes_back, has_ticket, is_cancelled, is_received, not_picked
    return ("Return Received" if is_received(r) else "Not Picked Up" if (not_picked(r) or is_cancelled(r)) and not comes_back(r)
            else "Claim Raised" if has_ticket(r) else "")


def ajio_back_of(path: Path) -> dict[str, str]:
    """"Cust Order No|Seller SKU" -> the line's return result (ajio_result)."""
    return {key: ajio_result(r) for key, r in ajio_master_rows(path)}


def ajio_back(out_dir: Path) -> dict[str, str] | None:
    """The AJIO SPF master's return results, None when it cannot be read (then no line is called not received)."""
    try:
        path = spf_master(AJIO_MASTER).download(out_dir / AJIO_MASTER)
        return ajio_back_of(path)
    except Exception:  # noqa: BLE001 - the recon goes on without it, and says so
        log.exception("AJIO SPF master not read: no return is called not received")
        return None


def paid_right(path: Path) -> pl.DataFrame:
    """The order lines an ORDERS MASTER file finds right (paid as due, or a return whose money went back), for recon.settled_since."""
    from ..orders_master import rows
    d = pl.read_excel(path, sheet_name="ORDERS", columns=["ORDER ID", "SKU", "PAYMENT STATUS", "PAID ON", "NET RECEIVED"],
                      schema_overrides={"ORDER ID": pl.Utf8, "SKU": pl.Utf8, "PAID ON": pl.Date, "NET RECEIVED": pl.Float64})
    twice = pl.len().over("ORDER ID", "SKU") > 1
    return (d.filter(~twice, pl.col("PAYMENT STATUS").is_in([rows.PAID, rows.NO_MONEY]))
             .select("ORDER ID", "SKU", "PAID ON", pl.col("NET RECEIVED").alias("NET")))


def with_courier(path: Path) -> pl.DataFrame:
    """Every order line of an ORDERS MASTER file and whether it is still out with the courier, or lost, with a claim still to raise (none at the
    portal, none it has answered, not too late), for recon.still_out."""
    from ..orders_master import rows
    d = pl.read_excel(path, sheet_name="ORDERS", columns=["ORDER ID", "SKU", "OUR STATUS", "CLAIM STATUS"],
                      schema_overrides=dict.fromkeys(("ORDER ID", "SKU", "OUR STATUS", "CLAIM STATUS"), pl.Utf8))
    done = [rows.CLAIM_PAID, rows.ACCEPTED, rows.REJECTED, rows.IN_REVIEW, rows.CLOSED, rows.TOO_LATE, rows.REFUSED]
    return d.select("ORDER ID", "SKU", (pl.col("OUR STATUS").is_in([rows.OUT, rows.LOST])
                                        & ~pl.col("CLAIM STATUS").fill_null("").is_in(done)).fill_null(False).alias("OUT"))


def orders_master(rep, out_dir: Path) -> tuple[pl.DataFrame, pl.DataFrame] | None:
    """paid_right and with_courier of the portal's saved ORDERS MASTER files of rep's years: what came after the newest payment file without
    asking the portal again. None when there is none or it cannot be read (the reconciliation then says so)."""
    from ..orders_master import pipeline, rows
    try:
        folder = agent_folder(rep.portal, pipeline.FOLDER, create=True)
        years = sorted({rows.year_of(m) for m in rep.raw["ORDER MONTH"].drop_nulls().unique()})
        found = [p for y in years if (p := folder.download(name := pipeline.file_name(rep.portal, y), out_dir / name))]
        return (pl.concat([paid_right(p) for p in found]), pl.concat([with_courier(p) for p in found])) if found else None
    except Exception:  # noqa: BLE001 - the recon goes on without it, and says so
        log.exception("%s orders master not read: payments after the newest payment file are not known", rep.portal)
        return None


def make(rep, out_dir: Path, args, today: date | None = None) -> str:
    """The portal's payment reconciliation from its business report (rep.raw, after finish()): written, uploaded
    unless --no-upload; one Telegram line."""
    today = today or date.today()
    back = {"MYNTRA": myntra_back, "AJIO": ajio_back}.get(rep.portal, lambda _: None)(out_dir)
    rec = recon.reconcile(rep.portal, rep.raw, today, back)
    later = orders_master(rep, out_dir)
    if later is not None:
        paid, orders = later
        log.info("%s: %s problem lines were put right after %s, by the orders master", rep.portal, recon.settled_since(rec, paid), rec.paid_to)
        log.info("%s: %s old Packed orders came or are settled, by the orders master", rep.portal, recon.still_out(rec, orders))
    out = write(rec, out_dir / file_name(rep))
    claims = write_claims(rec, out_dir / file_name(rep, "CLAIM"))
    data = dash.summary(rec, today)
    if not args.no_upload:
        upload(out, rep.portal)
        claim_id = upload(claims, rep.portal, "CLAIM")
        dashboard.publish(dash.KEYS[rep.portal], {**data, "file": f"https://drive.google.com/file/d/{claim_id}/view"})
    text = f"💰 <b>{rep.portal}</b> payment recon: {data['claim']['count']:,} orders to claim, ₹{data['claim']['amount']:,.0f}"
    if data["claim"]["estimated"]:
        text += f" ({data['claim']['estimated']:,} not paid, amount estimated)"
    if data["late"]["count"]:
        text += f"; {data['late']['count']:,} more (₹{data['late']['amount']:,.0f}) are too late: over {data['window']} days since the settlement"
    if data["missing"]["count"]:
        text += f"; {data['missing']['count']:,} more (about ₹{data['missing']['amount']:,.0f}) sit on a payout missing from the payment reports: check it first"
    notes = []
    if rec.left_out:
        notes.append(f"{rec.left_out:,} lines left out, payment not known ({recon.month_text(rec.left_out_months)})")
    if rec.coupon > TOLERANCE_NOTE:
        notes.append(f"₹{rec.coupon:,.0f} of the final amount is mostly the delivery charge customers paid, which Myntra does not settle: not short")
    if rec.no_value:
        notes.append(f"{rec.no_value:,} delivered lines have no value to check the payment against (AJIO: no invoice value): "
                     f"₹{rec.no_value_paid:,.2f} received on them is in no total")
    if rec.no_estimate:
        notes.append(f"{rec.no_estimate:,} unpaid lines have no sale value: their amount is not known and not in the total")
    if later is None and rec.paid_to:
        notes.append(f"orders master not read: an order paid after {rec.paid_to:%d %b} still shows as not paid")
    if rep.portal in ("MYNTRA", "AJIO") and back is None:
        notes.append("SPF master not read: item-not-received check skipped")
    text += f" ⚠️ {telegram.esc('; '.join(notes))}" if notes else ""
    return text
