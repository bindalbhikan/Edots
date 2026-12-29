"""What the order reconciliation reads. Nothing is asked of a portal: the order reports are those of the 9 AM reports batch."""
from __future__ import annotations

import logging
import tempfile
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..core import daily_reports
from ..core.config import env, num
from ..core.tables import pajio_date, pany_date, pclean_id, pcol, pnum
from ..return_recon.recon import order_of_item
from .steps import PORTAL_SCHEMA

log = logging.getLogger("bindal.order_recon")

STALE_DAYS = 3              # a report whose data ends longer ago says nothing about where a parcel is today
MYNTRA_DAYS = 30            # the 9 AM batch's orders report; an older one would show statuses of weeks ago
OLD_RETURNS = 10            # a Returns report saved longer ago says "init" of returns that are back by now
OLDER_DAYS = 120            # an order from before the list stays on it this long while its return is open (claims close at 90 to 120)


def _text(c: str) -> pl.Expr:
    return pl.col(c).cast(pl.Utf8).str.strip_chars().fill_null("")


def _day(c: str) -> pl.Expr:
    """A report's date; 1970 (Myntra's "no date") as none."""
    d = pany_date(pl.col(c)).dt.date()
    return pl.when(d > date(2000, 1, 1)).then(d)


def flipkart_returns(files: list[Path], today: date) -> pl.DataFrame:
    """The Returns reports' items (oldest file first, a later one wins): whether the return is delivered back to us, the day it was
    approved and the AWB it travels on. One that was cancelled has gone=False: the piece stays with the customer. A report's age is the
    newest return completed in it: one of OLD_RETURNS days ago cannot say that a return is not back yet (p_back null)."""
    from ..core.tables import read_excel_text
    from ..return_recon.recon import clean_awb
    frames = []
    for f in files:
        d = read_excel_text(f, "Returns")
        day = _text("return_completion_date")
        made = d.select(pl.coalesce(pany_date(day).dt.date(), day.str.to_date("%d/%m/%Y", strict=False)).max()).item()
        frames.append(d.with_columns(pl.lit(made is not None and (today - made).days <= OLD_RETURNS).alias("_new")))
    d = pl.concat(frames, how="diagonal_relaxed").unique(["return_id", "order_item_id"], keep="last", maintain_order=True)
    status = _text("return_status").str.to_lowercase()
    live = pl.col("gone")
    return (d.select(_text("order_item_id").alias("_item"), (status != "cancelled").alias("gone"),
                     pl.when(status == "completed").then(True).when(pl.col("_new")).then(False).alias("p_back"),
                     _day("return_approval_date").alias("_approved"),
                     pl.col("reverse_logistics_tracking_id").map_elements(clean_awb, return_dtype=pl.Utf8).alias("p_return_awb"))
             # a cancelled return and the one asked for after it: the later one is what happened
             .group_by("_item", maintain_order=True).agg(live.any(), pl.col("p_back").filter(live).last(), pl.col("_approved").filter(live).last(),
                                                         pl.col("p_return_awb").filter(live & (pl.col("p_return_awb") != "")).last()))


def flipkart_lines(orders: pl.DataFrame, returns: pl.DataFrame | None = None) -> pl.DataFrame:
    """The Orders report's lines the seller packs (FBF is Flipkart's own warehouse), each with its return (`flipkart_returns`), by the
    item id both reports write. A return in the Returns report counts whatever status the order has: it stays on DELIVERED for days."""
    from ..business_report.flipkart import pclean
    kind = _text("fulfilment_type").str.replace_all(r"[\s_]", "").str.to_uppercase()
    status = _text("order_item_status").str.to_uppercase()
    off = pl.col("cancelled_quantity").fill_null(0) if "cancelled_quantity" in orders.columns else pl.lit(0)     # pieces of the item cancelled, the others go on
    d = orders.filter(kind != "FBF").select(
        pl.lit("FLIPKART").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), _text("order_id").alias("ORDER"),
        _text("order_id").alias("PORTAL ORDER ID"),
        _text("delivery_tracking_id").str.replace(r"^[^:]*:", "").str.to_uppercase().alias("AWB"),       # "DTr:FMP..."
        pclean(pl.col("sku")).alias("SKU"), (pnum(pl.col("quantity")).fill_null(1) - off).alias("QTY"), _day("order_date").alias("DAY"),
        status.alias("PORTAL STATUS"), status.is_in(["CANCELLED", "REJECTED"]).alias("p_cancelled"),
        _day("dispatched_date").alias("p_picked"), pl.lit(False).alias("p_moving"), (status == "DELIVERED").alias("p_delivered"),
        status.is_in(["RETURNED", "RETURN_REQUESTED"]).alias("p_returned"), _day("order_return_approval_date").alias("p_return_day"),
        pl.lit(None).alias("COURIER"), pl.lit(None).alias("p_return_courier"), pl.lit(None).alias("p_order_qty"), (status == "APPROVAL_HOLD").alias("p_hold"),
        _text("order_item_id").alias("_item"))
    if returns is None:
        returns = pl.DataFrame(schema={"_item": pl.Utf8, "gone": pl.Boolean, "p_back": pl.Boolean, "_approved": pl.Date, "p_return_awb": pl.Utf8})
    d = d.join(returns, on="_item", how="left", maintain_order="left")
    kept = ~pl.col("gone").fill_null(True)          # the return was cancelled: the customer keeps the piece
    return d.with_columns(((pl.col("p_returned") & ~kept) | pl.col("gone").fill_null(False)).alias("p_returned"),
                          (pl.col("p_delivered") | (pl.col("p_returned") & kept)).alias("p_delivered"),
                          pl.coalesce("p_return_day", "_approved").alias("p_return_day")) \
            .select(list(PORTAL_SCHEMA)).cast(PORTAL_SCHEMA)       # type: ignore[arg-type]


def ajio_lines(orders: pl.DataFrame, rtv: pl.DataFrame | None) -> pl.DataFrame:
    """The Dropship order report's lines, with the return each has in the RTV report. A pickup that was cancelled or failed its quality
    check is no return: the customer keeps the piece. Delivered back: the SPF bot's rule (`claims.delivered_on`), since the courier's
    column stays on "Return Intransit" for most returns AJIO calls delivered and dates."""
    from ..ajio_spf.claims import DELIVERED_STATUSES
    from ..business_report.ajio import with_skus, without_called_off
    status = _text("Status")
    d = orders.select(
        pl.lit("AJIO").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pclean_id(_text("FWD Seller Order NO")).alias("ORDER"),
        _text("Cust Order No").alias("PORTAL ORDER ID"), pclean_id(_text("FWD AWB")).str.to_uppercase().alias("AWB"),
        _text("Seller SKU").alias("SKU"), pnum(pl.col("Order Qty")).fill_null(1).alias("QTY"),
        pajio_date(pl.col("Cust Order Date")).dt.date().alias("DAY"), status.alias("PORTAL STATUS"),
        (status.str.to_lowercase() == "cancelled").alias("p_cancelled"),
        pajio_date(pl.col("Pickup Timestamp")).dt.date().alias("p_picked"), pl.lit(False).alias("p_moving"),
        (status.str.to_lowercase() == "delivered").alias("p_delivered"), pcol(orders, "FWD Carrier").alias("COURIER"),
        pl.lit(None).alias("p_order_qty"), pl.lit(None).alias("p_hold"))
    keys = ["PORTAL ORDER ID", "SKU"]
    rtv = None if rtv is None else without_called_off(with_skus(rtv, orders))
    if rtv is None or not rtv.height:
        back = pl.DataFrame(schema={"PORTAL ORDER ID": pl.Utf8, "SKU": pl.Utf8, "p_return_day": pl.Date, "p_return_awb": pl.Utf8,
                                    "p_return_courier": pl.Utf8, "p_back": pl.Boolean})
    else:
        cols = {str(c).strip().casefold(): c for c in rtv.columns}
        state = _text(cols["3pl delivery status"]).str.to_lowercase()
        awb = pclean_id(pcol(rtv, "Return AWB No").fill_null("")).str.to_uppercase()
        home = ((state == "return delivered") | pcol(rtv, "Return Status").fill_null("").str.strip_chars().str.to_uppercase().is_in(list(DELIVERED_STATUSES))
                | (pcol(rtv, "Return Delivered Date").fill_null("").str.strip_chars() != ""))
        # Return QTY 0 with neither a status nor a challan: called off, no parcel exists (the SPF bot's claims.no_piece)
        blank = lambda c: pcol(rtv, c).fill_null("") == ""  # noqa: E731
        off = (pnum(pcol(rtv, "Return QTY")) == 0).fill_null(False) & blank("Return Status") & blank("Delivery Challan No")
        back = (rtv.filter(home | ~(state.str.contains("cancel|qc failed") | off))
                   .select(_text(cols["cust order no"]).alias("PORTAL ORDER ID"), _text(cols["seller sku"]).alias("SKU"),
                           pajio_date(pl.col(cols["return created date"])).dt.date().alias("p_return_day"),
                           pl.when(awb != "").then(awb).alias("p_return_awb"), pcol(rtv, "Return Carrier Name").alias("p_return_courier"),
                           home.alias("p_back"))
                   .group_by(keys, maintain_order=True).agg(pl.col("p_return_day").min(), pl.col("p_return_awb").drop_nulls().last(),
                                                            pl.col("p_return_courier").drop_nulls().last(), pl.col("p_back").all()))
    d = d.join(back.with_columns(pl.lit(True).alias("p_returned")), on=keys, how="left", maintain_order="left")
    return d.with_columns(pl.col("p_returned").fill_null(False)).select(list(PORTAL_SCHEMA)).cast(PORTAL_SCHEMA)  # type: ignore[arg-type]


def myntra_lines(orders: pl.DataFrame, account: str) -> pl.DataFrame:
    """The Seller_Orders_Report's PPMP lines (SJIT / FBM leaves from Myntra's own warehouse). An RTO is a return, with status F
    too: Myntra marks a returned RTO cancelled (the business report's rule)."""
    status = _text("order status").str.to_uppercase()
    rto = _day("rto creation date")
    return orders.filter(~_text("po_type").str.to_uppercase().is_in(["FBM", "SJIT"])).select(
        pl.lit("MYNTRA").alias("PORTAL"), pl.lit(account).alias("ACCOUNT"), _text("seller order id").alias("ORDER"),
        _text("store order id").str.strip_chars_start("'").alias("PORTAL ORDER ID"),
        _text("order tracking number").str.to_uppercase().alias("AWB"), _text("seller sku code").alias("SKU"),
        pl.lit(1.0).alias("QTY"), _day("created on").alias("DAY"), status.alias("PORTAL STATUS"),
        ((status == "F") & rto.is_null()).alias("p_cancelled"), _day("fmpu date").alias("p_picked"),
        (status == "SH").alias("p_moving"), ((status == "C") | _day("delivered on").is_not_null()).alias("p_delivered"),
        ((status == "RTO") | rto.is_not_null() | (_day("return creation date").is_not_null() & (status != "F"))).alias("p_returned"),
        pl.coalesce(rto, _day("return creation date")).alias("p_return_day"), pl.lit(None).alias("COURIER"),
        pl.lit(None).alias("p_return_awb"), pl.lit(None).alias("p_return_courier"), pl.lit(None).alias("p_back"),
        pl.lit(None).alias("p_order_qty"), pl.lit(None).alias("p_hold"),
    ).cast(PORTAL_SCHEMA)       # type: ignore[arg-type]


# ------------------------------------------------------------------ reading

def _concat(frames: list[pl.DataFrame]) -> pl.DataFrame:
    return pl.concat(frames, how="diagonal_relaxed") if frames else pl.DataFrame()


def _fresh(name: str, through: date, last: date, notes: list[str]) -> None:
    """A saved report that ends too long ago stops the portal's part; one a day or two behind is named."""
    if through < last - timedelta(days=STALE_DAYS):
        raise RuntimeError(f"the newest saved report ends on {through:%d %b}")
    if through < last:
        notes.append(f"{name}: the saved report ends on {through:%d %b}")


def flipkart(first: date, last: date, dest: Path, notes: list[str]) -> pl.DataFrame:
    from ..business_report.flipkart import one_line_per_item
    from ..core.tables import read_excel_text
    saved = daily_reports.latest("FLIPKART", "orders", dest)
    if saved is None:
        raise RuntimeError("no saved order report")
    _fresh("Flipkart orders", saved.last, last, notes)
    orders = one_line_per_item(read_excel_text(saved.path, "Orders"))
    try:
        from ..return_recon.pipeline import flipkart_files
        returns = flipkart_returns(flipkart_files(last + timedelta(days=1), dest), last + timedelta(days=1))
    except Exception as exc:  # noqa: BLE001 - the orders still count
        log.warning("Flipkart returns not read: %s", exc)
        notes.append(f"Flipkart returns report not read: its returns are not judged ({str(exc)[:80]})")
        returns = None
    return flipkart_lines(orders, returns)


def ajio(first: date, last: date, dest: Path, notes: list[str]) -> pl.DataFrame:
    from ..core.tables import read_excel_text
    out = {}
    for kind in ("orders", "returns"):
        got = daily_reports.read("AJIO", kind, first, last, dest / kind)
        if got.through is None:
            raise RuntimeError(f"no saved {kind} report")
        _fresh(f"AJIO {kind}", got.through, last, notes)
        if early := [d for d in got.missing if d < got.through]:
            notes.append(f"AJIO {kind}: no saved report for {daily_reports.missing_text(early)}")
        out[kind] = _concat([read_excel_text(f.path, 0, engine="openpyxl") for f in got.files if f.path.stat().st_size])
    if not out["orders"].height:
        raise RuntimeError("the saved order report is empty")
    lines = ajio_lines(out["orders"], out["returns"])
    try:
        times = ajio_pickups(dest)
    except Exception as exc:  # noqa: BLE001 - AJIO's own times still count
        log.warning("AJIO TAT master not read: %s", exc)
        notes.append("AJIO TAT master not read: a parcel AJIO gives no pickup time may be listed as not picked up")
        return lines
    return lines.with_columns(pl.coalesce("p_picked", pl.col("AWB").replace_strict(times, default=None, return_dtype=pl.Date)))


def ajio_pickups(dest: Path) -> dict[str, date]:
    """AWB -> pickup day in the AJIO TAT master (OMSGuru's courier scans): AJIO's own report lacks it for some parcels."""
    from ..ajio_tat.pipeline import MASTER_NAME, read_master_xlsx
    from ..core.drive import DriveFile, DriveFolder
    folder, file_id = env("TAT_DRIVE_FOLDER_ID"), env("TAT_DRIVE_FILE_ID")
    if folder:
        file_id = DriveFolder(folder).children().get(MASTER_NAME, {}).get("id", "")
    if not file_id:
        raise RuntimeError(f"{MASTER_NAME} not found")
    df, _ = read_master_xlsx(DriveFile(file_id).download(dest / MASTER_NAME))
    got = df.filter(pl.col("Pickup Time").is_not_null()).select(_text("AWB").str.to_uppercase(), pl.col("Pickup Time").dt.date())
    return {a: d for a, d in got.iter_rows() if a}


def myntra(first: date, last: date, dest: Path, notes: list[str]) -> pl.DataFrame:
    """Each account by itself: one that cannot be read is named and its parcels are not judged on the portal's side."""
    import io
    import zipfile

    from ..core.tables import read_text_csv
    from ..portals import myntra as mp
    from ..return_analysis.sources import myntra_portal
    first = max(first, last - timedelta(days=MYNTRA_DAYS - 1))
    days = [first + timedelta(days=i) for i in range((last - first).days + 1)]
    out = []
    for account in mp.ACCOUNTS:
        try:
            portal = myntra_portal(account)
            files, covered = portal.reports(days, wait_minutes=int(num("ORDER_RECON_WAIT_MINUTES", 3)), ask=False)
            mp.save_to_worker(env, portal.cookies(), account)
            frames = []
            for _, data in files:                                   # newest first
                if data[:2] == b"PK":
                    with zipfile.ZipFile(io.BytesIO(data)) as z:
                        data = z.read(next(n for n in z.namelist() if n.lower().endswith(".csv")))
                stamp = mp.data_stamp(data.decode("utf-8-sig", "replace"))
                if stamp and stamp.date() >= last - timedelta(days=STALE_DAYS):
                    frames.append(read_text_csv(data, na_words=True))
            if not frames:
                raise RuntimeError("no fresh orders report from the 9 AM batch")
            df = _concat(frames).unique("order line id", keep="first", maintain_order=True)
            out.append(myntra_lines(df, account).filter(pl.col("DAY") >= first))
            if gone := sorted(set(days) - covered):
                notes.append(f"Myntra {account}: no orders report for {daily_reports.missing_text(gone)}")
        except Exception as exc:  # noqa: BLE001 - the other accounts still count
            log.warning("Myntra %s orders not read: %s", account, exc)
            notes.append(f"Myntra {account} orders not read ({str(exc)[:80]})")
    if not out:
        raise RuntimeError("no account could be read")
    return _concat(out)


def portals(first: date, last: date, dest: Path, notes: list[str]) -> pl.DataFrame:
    """Every portal's order lines of first..last; a portal that fails is named and left out."""
    frames = [pl.DataFrame(schema=PORTAL_SCHEMA)]
    for name, read in (("Myntra", myntra), ("AJIO", ajio), ("Flipkart", flipkart)):
        try:
            folder = dest / name.lower()
            folder.mkdir(parents=True, exist_ok=True)
            got = read(first, last, folder, notes)
            frames.append(got.filter(pl.col("DAY").is_between(first, last)))
            log.info("%s: %d order lines", name, frames[-1].height)
        except Exception as exc:  # noqa: BLE001
            log.exception("%s order report not read", name)
            notes.append(f"{name} order report not read: its parcels are followed only up to packing ({str(exc)[:80]})")
    return pl.concat(frames)


@dataclass
class Returns:
    """What the portals' return registers know. home: account group ("MYNTRA", "MYNTRA EXIM", "AJIO") -> the AWBs of the returns nobody has
    to look for (delivered back, booked in, paid as a claim, called off), None: not read. open: the AWBs of the returns Myntra's register
    holds and calls open, None: not read. claims: AWB -> the SPF ticket raised for it. ids: AWB -> (Myntra's order id, its status) there.
    older: the open returns of orders from before the list (PORTAL_SCHEMA)."""
    home: dict[str, set[str] | None] = field(default_factory=dict)
    open: set[str] | None = None
    claims: dict[str, str] = field(default_factory=dict)
    ids: dict[str, tuple[str, str]] = field(default_factory=dict)
    older: pl.DataFrame = field(default_factory=lambda: pl.DataFrame(schema=PORTAL_SCHEMA))


def _open_return(**more) -> dict:
    return {**dict.fromkeys(PORTAL_SCHEMA), "AWB": "", "SKU": "", "QTY": 1.0, "ACCOUNT": "", "p_cancelled": False, "p_moving": False,
            "p_delivered": False, "p_returned": True, "p_back": False, **more}


def myntra_transit(path: Path) -> tuple[set[str], list[tuple[dict, str]]]:
    """(the AWBs of the settled returns, [(open return, its ticket)]) of the SPF master's RETURN IN TRANSIT sheet: every return Myntra does
    not call delivered back. Settled: booked in, paid or accepted as a claim, or handed over by the courier's POD."""
    from ..core.tables import clean_id
    from ..myntra_spf.pipeline import final_status, not_worked
    from ..return_recon import sources as rs
    done, still = set(), []
    for d in rs.master_rows(path, "RETURN IN TRANSIT"):
        if not_worked(d):
            continue
        out, back = (clean_id(d.get(c)).upper() for c in ("forward_tracking_number", "return_tracking_number"))
        made, end = rs.to_date(d.get("return_created_date")) or rs.to_date(d.get("order_rto_date")), final_status(d)
        if end in ("Return Received", "SPF Paid", "SPF Accepted") or str(d.get("RETURN POD") or "").strip().upper() == "YES":
            done |= {out, back}
            if made and (date.today() - made).days <= OLDER_DAYS:         # so that the log says why a return Myntra still calls open is not listed
                log.debug("Settled return: %s | %s | %s | %s | %s | %s | %s", d.get("ACCOUNT"), d.get("seller_order_id"), out, back, made,
                          end or "courier's POD", d.get("OMSGURU STATUS"))
            continue
        still.append((_open_return(**{
            "PORTAL": "MYNTRA", "ACCOUNT": str(d.get("ACCOUNT") or ""), "ORDER": str(d.get("seller_order_id") or "").strip(),
            "PORTAL ORDER ID": str(d.get("STORE ORDER ID") or "").strip(), "AWB": out, "PORTAL STATUS": str(d.get("status") or "").strip(),
            "p_return_day": made, "p_return_awb": back or None}),
            clean_id(d.get("TICKET ID"))))
    return done, still


def ajio_transit(path: Path) -> tuple[set[str], list[tuple[dict, str]]]:
    """The same of the AJIO SPF master's sheet; settled there also: paid with nothing taken back, or called off (`claims.where`)."""
    from ..ajio_spf import claims
    from ..core.tables import clean_id, read_excel_text
    done, still = set(), []
    for d in read_excel_text(path, "RETURN IN TRANSIT").iter_rows(named=True):
        out, back = clean_id(d["FWD AWB"]).upper(), clean_id(d["Return AWB No"]).upper()
        if claims.is_received(d) or claims.where(d) != claims.ON_WAY:
            done.add(back)
            continue
        ticket = claims.txt(d["TICKET ID"]) if claims.has_ticket(d) else ""
        day = pl.DataFrame({"d": [d["FWD PO Date"], d["Return Created Date"]]}, schema={"d": pl.Utf8}).select(pany_date(pl.col("d")).dt.date()).to_series()
        still.append((_open_return(**{
            "PORTAL": "AJIO", "ORDER": clean_id(d["FWD Seller Order ID"]), "PORTAL ORDER ID": claims.txt(d["Cust Order No"]), "AWB": out,
            "SKU": claims.txt(d["SELLER SKU"]), "DAY": day[0], "PORTAL STATUS": claims.txt(d["Return Status"]), "p_return_day": day[1],
            "p_return_awb": back or None, "p_return_courier": claims.txt(d["Return Carrier Name"]) or None}), ticket))
    return done, still


def flipkart_older(first: date, today: date, dest: Path) -> pl.DataFrame:
    """The open returns of Flipkart's orders of the months before the list, from the order reports in PORTAL REPORTS."""
    from ..business_report.flipkart import one_line_per_item
    from ..core import portal_reports
    from ..core.tables import read_excel_text
    from ..return_recon.pipeline import flipkart_files, months_back
    frames, month = [], date(first.year, first.month, 1)
    while month >= months_back(today - timedelta(days=OLDER_DAYS), 0):
        frames += [read_excel_text(f, "Orders").with_columns(_file=pl.lit(str(f))) for f in portal_reports.load("FLIPKART", month, "sale", dest)]
        month = months_back(month, 1)
    if not frames:
        raise RuntimeError("no order report of the months before")
    lines = flipkart_lines(one_line_per_item(_concat(frames)), flipkart_returns(flipkart_files(today, dest, OLDER_DAYS), today))
    # of an order with a replacement one piece can be booked in, and the GRN's order id does not say which
    return lines.with_columns(pl.col("QTY").sum().over("ORDER").alias("p_order_qty")).filter(pl.col("p_returned") & ~pl.col("p_back"))


def returns_known(first: date, today: date, dest: Path, notes: list[str]) -> Returns:
    """The return registers of every portal; one that fails is named and the others still count."""
    from ..return_recon import pipeline as rr, sources as rs
    got, older = Returns(), []

    def master(name: str) -> Path:
        file = rr.spf_master(name)
        path = file.download(dest / name)
        rs.fresh(name, file.meta.get("modifiedTime"), datetime.now())
        return path

    def keep(group: str, done: set[str], still: list[tuple[dict, str]]) -> None:
        waiting = {a for r, _ in still for a in (r["AWB"], r["p_return_awb"]) if a}         # one piece of a parcel can be back, the other not
        got.home[group] = done - waiting - {""}
        got.claims.update({a: t for r, t in still if t for a in (r["AWB"], r["p_return_awb"]) if a})
        older.extend(r for r, _ in still)

    def myntra_master() -> None:
        path = master("MYNTRA SPF MASTER.xlsx")
        done, still = myntra_transit(path)
        got.open = {a for r, _ in still for a in (r["AWB"], r["p_return_awb"]) if a}
        got.ids = {a: (r["PORTAL ORDER ID"], r["PORTAL STATUS"]) for r, _ in still for a in (r["AWB"], r["p_return_awb"]) if a}
        keep("MYNTRA", done | {a.upper() for r in rs.myntra(path) for a in (r.forward_awb, r.return_awb) if a}, still)

    def exim() -> None:
        keep("MYNTRA EXIM", {a.upper() for r in rs.myntra_exim(today) for a in (r.forward_awb, r.return_awb) if a}, [])

    def flipkart_months() -> None:
        older.extend(flipkart_older(first, today, dest).to_dicts())
    for name, read, lost in (("Myntra", myntra_master, "its delivered returns were not read, so its returns are not judged"),
                             ("Myntra Exim", exim, "its delivered returns were not read, so its returns are not judged"),
                             ("AJIO SPF master", lambda: keep("AJIO", *ajio_transit(master("AJIO MASTER.xlsx"))), "older orders' open returns are not listed"),
                             ("Flipkart older orders", flipkart_months, "their open returns are not listed")):
        try:
            read()
        except Exception as exc:  # noqa: BLE001 - the other registers still count
            log.exception("%s returns not read", name)
            notes.append(f"{name}: {lost} ({str(exc)[:80]})")
            if name.startswith("Myntra"):
                got.home[name.upper()] = None
    since = today - timedelta(days=OLDER_DAYS)
    d = pl.DataFrame(older, schema=PORTAL_SCHEMA)
    got.older = d.filter(pl.coalesce("DAY", "p_return_day").is_between(since, first - timedelta(days=1)) | (pl.col("DAY").is_null() & (pl.col("p_return_day") >= since)))
    log.info("Returns known to be settled or back: %s; %d open returns of older orders; %d claims", {k: len(v) for k, v in got.home.items() if v is not None},
             got.older.height, len(got.claims))
    return got


def erp_data(first: date) -> tuple[dict[str, date], set[str], set[str]]:
    """(AWB -> the day of its first label print, the AWBs booked back in the GRN, the orders booked back in it: many lines have
    the order only in their item id)."""
    from ..labels.pipeline import first_prints
    from ..portals.erp import DISPATCH_HEADERS, DISPATCH_REPORT, Erp
    erp = Erp.from_env()
    erp.login()
    rows = erp.report(DISPATCH_REPORT, DISPATCH_HEADERS, where=[("TRANS_DATE", ">=", f"{first:%Y-%m-%d}T00:00:00")])
    labels = {awb: r["Created On"].date() for awb, r in first_prints(rows).items() if isinstance(r["Created On"], datetime)}
    lines = erp.grn()
    grn = {str(r.get("Order Tracking Id") or "").strip().upper() for r in lines} - {"", "-"}
    orders = {order_of_item(r.get("Order Item Id")) for r in lines} - {""}
    if not labels or not grn:
        raise RuntimeError(f"the ERP gave {len(labels)} label prints and {len(grn)} returns")
    return labels, grn, orders


def vms_scans(first: date, last: date) -> set[str]:
    from ..vms.vms import VmsClient
    vms = VmsClient(env("VMS_USERNAME"), env("VMS_PASSWORD"))
    vms.login()
    scans = {a.upper() for a in vms.scanned_awbs(first, last)}
    if not scans:
        raise RuntimeError("VMS gave no scan")
    return scans


def myntra_numbers() -> dict[str, str]:
    """Another courier's AWB -> the Myntra number on the label, as the VMS working read it (its workbook's hidden sheet)."""
    from ..core.drive import DriveFile
    from ..core.tables import read_excel_text
    from ..vms.workbook import AWB_SHEET
    path = DriveFile(env("VMS_DRIVE_FILE_ID")).download(Path(tempfile.mkdtemp(prefix="recon_")) / "vms.xlsx")
    d = read_excel_text(path, AWB_SHEET).drop_nulls(["Courier AWB", "Myntra AWB"])
    return {a.strip().upper(): m.strip().upper() for a, m in d.select("Courier AWB", "Myntra AWB").iter_rows()}


def return_awbs(client, rows: pl.DataFrame) -> dict[tuple[str, str], tuple[str, str]]:
    """{(order, AWB): the return's own (AWB, courier)} of OMSGuru's order pages, for the returns whose portal report has none."""
    from concurrent.futures import ThreadPoolExecutor

    from ..return_recon.sources import order_page
    asked = rows.filter((pl.col("LEG") == "back") & (pl.col("p_return_awb").fill_null("") == "")).select("ORDER", "AWB").unique(maintain_order=True).rows()
    with ThreadPoolExecutor(max_workers=4) as pool:
        got = list(pool.map(lambda x: order_page(client, x[1], x[0]), asked))
    found = {key: page for key, page in zip(asked, got) if page[0]}
    log.info("OMSGuru order pages: %d of %d returns have an AWB of their own", len(found), len(asked))
    return found


def received(client, rows: pl.DataFrame) -> dict[str, tuple[bool | None, str]]:
    """{ID: (whether OMSGuru booked the return in, its status there)} of the returns about to be listed: in when every piece of the parcel is;
    None: a page was not read. An order OMSGuru does not find is not in it."""
    from ..portals.omsguru_returns import ReturnLookup
    asked = [{"id": r["ID"], "return_awb": (r["TRACKED"] or "").split(", ")[0], "forward_awb": r["AWB"], "order_id": r["ORDER"], "sku": sku}
             for r in rows.iter_rows(named=True) for sku in (r["SKU"] or "").split(", ")]
    if not asked:
        return {}
    found, failed = ReturnLookup(client).lookup_many(asked)
    out: dict[str, tuple[bool | None, str]] = {}
    for a, got in found:
        here = got["received_row"] is not None
        out[a["id"]] = (here and out.get(a["id"], (True, ""))[0], got["status"] or "")
    return {**out, **{a["id"]: (None, "") for a in failed}}
