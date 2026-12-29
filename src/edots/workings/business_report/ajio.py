"""AJIO sale / return analysis (business reporting): the Myntra layout (workbook.py) from the AJIO
reports kept in PORTAL REPORTS.

  ORDER REPORT    Dropship order report: one row per order line (Cust Order No + Seller SKU), status,
                  Selling Price (what the customer paid), Invoice Value (what AJIO pays us)
  RETURN REPORT   Dropship RTV report: one row per return line; RVP / REPL / SELF_SHIP and
                  SELF_SHIP_WITHOUT_SHIPPING_CHARGE =
                  customer return (REPL = exchange, counted as a return as on Myntra), RTO = RTO
  PAYMENT REPORT  SRM statement of accounts (the AJIO ledger; owner's rules, 2 Nov and 9 Dec 2026): G4 = an
                  invoice posted (REFERENCE = the Seller Invoice No), paid only once it is cleared
                  (CLEARINGDOCUMENTDATE, about 40 days later); IC = a payment reversed for a
                  return (INVOICE REFERENCE NUMBER = the DOCNO of that invoice's G4), the rest (bank
                  clearing, TOT, ads, holds) are neither received nor reversed money of an order line.
                  A saved month's file is as old as its day: its open invoices are read again (portal_monthly.ajio_ledger_again)

  MONTHLY REPORT  the owner's monthly file (sheet SALE, Oct-25 to Jan-26): the order report's lines less the cancelled
                  ones and without Description, carrier or SLA (price and invoice value the same as the order report
                  on all 626 + 838 lines both have, Dec-25 and Jan-26). It adds the lines the order report does not
                  have (SOURCE = Monthly file).
  OMSGURU REPORT  business_report/oms.py: the status of each line, and the lines of days no order report or monthly file reaches
                  (SOURCE = OMSGuru: order id, SKU, qty, status, its value as INVOICE VALUE, no selling price)

FINAL STATUS: Customer Return / RTO from the RTV line (return qty > 0 or a credit note), Cancelled (status Cancelled),
Delivered (status Delivered, no return; or Shipped, or PO created / Ready to ship with a shipment date and an invoice or a pickup, over
SHIPPED_DAYS before the latest day the order and return reports reach, with no return: a report's status is as old as
its file; not the run date, so the same files give the same report), In Transit (Shipped lately and the rest).
SALE VALUE = Selling Price x qty; NET SETTLEMENT = the cleared G4 (INVOICE PAID) less IC reversed (sign turned so money
to us is positive), both matched by invoice number. An invoice not cleared yet is no money received: its G4 less its IC is
INVOICE TO COME, its IC CREDIT NOTE TO COME, and its NET SETTLEMENT is empty. An invoice can hold several order lines: each gets the
G4 of its own Invoice Value (what is over goes to the lines the order report gives no value), and an IC goes to the order line of
its return, by the delivery challan (debits()), so no rupee counts twice and no delivered piece carries another one's return.
INVOICE VALUE of a line a month's report was saved too early for (0, mostly "PO created"): the owner's monthly file's (moved_on()), else its
Total Value when the G4 agrees (invoiced()).
BRAND from the order report; CATEGORY = the article type Myntra lists the same design under (MasterSheet
channel AJIO for the design), else the order's Description.
"""
from __future__ import annotations

import logging
from pathlib import Path

from typing import TYPE_CHECKING

from datetime import date, datetime

from ..payment_recon.recon import AJIO_TDS
from .workbook import Report

if TYPE_CHECKING:
    import polars as pl

log = logging.getLogger("bindal.business_report")
AJIO_FMT = "%a %b %d %H:%M:%S %Y"
CUSTOMER = {"RVP", "REPL", "SELF_SHIP", "SELF_SHIP_WITHOUT_SHIPPING_CHARGE"}
SHIPPED_DAYS = 60
TO_COME = "Invoiced, Not Paid Yet"               # PAYMENT STATUS of an invoice AJIO posted and has not cleared
NOT_MOVED = {"po created", "ready to ship"}     # order report statuses before Shipped


from ..core.tables import pclean_id, pnum  # noqa: E402 - one number reader (docs/CENTRALISE.md)

def read(files: list[Path]) -> "pl.DataFrame":
    """Every file's first sheet as one Polars text table (`_file` = the file's name)."""
    import polars as pl

    from ..core.tables import read_excel_text
    # openpyxl engine: AJIO's texts keep their outer spaces, as pandas read them (core/tables.read_excel_text)
    frames = [read_excel_text(f, 0, engine="openpyxl").with_columns(_file=pl.lit(f.name)) for f in files]
    frames = [f for f in frames if f.height]
    return pl.concat(frames, how="diagonal_relaxed") if frames else pl.DataFrame()


MONTHLY_COLUMNS = {"cust order no": "Cust Order No", "fwd seller order no": "FWD Seller Order NO", "seller invoice no": "Seller Invoice No",
                   "status": "Status", "jiocode": "JioCode", "seller style code": "Seller Style Code", "seller sku": "Seller SKU",
                   "shipped qty": "Order Qty", "listing mrp": "Listing MRP", "selling price": "Selling Price",
                   "invoice value": "Invoice Value", "brand": "Brand", "fulfillment type": "Fulfillment Type"}


def read_monthly(files: list[Path]) -> "pl.DataFrame":
    """The SALE sheet of the owner's monthly files in the order report's columns; a later file's line wins (Polars)."""
    import polars as pl

    from ..core.tables import pany_date, read_excel_text, sheet_names, unread_dates
    frames = []
    for f in files:                                                  # in month order
        sheet = next(s for s in sheet_names(f) if s.strip().lower() == "sale")
        df = read_excel_text(f, sheet, engine="openpyxl")             # outer spaces kept, as pandas read them
        df = df.rename({c: " ".join(str(c).split()).lower() for c in df.columns})
        df = df.with_columns(_day=pany_date(pl.col("cust order date")))
        unread_dates(df.filter(pl.col("cust order no").is_not_null()), "cust order date", "_day", f.name, log)
        df = df.filter(pl.col("cust order no").is_not_null() & pl.col("_day").is_not_null())     # no total row
        frames.append(df.select(*[(pl.col(c) if c in df.columns else pl.lit(None, dtype=pl.Utf8)).alias(name)
                                  for c, name in MONTHLY_COLUMNS.items()],
                                pl.col("_day").dt.strftime(AJIO_FMT).alias("Cust Order Date"), pl.lit(f.name).alias("_file")))
    if not frames:
        return pl.DataFrame()
    m = pl.concat(frames, how="diagonal_relaxed").with_columns(_key=_key("Cust Order No", "Seller SKU"))
    return m.unique("_key", keep="last", maintain_order=True).drop("_key")


def forward_values(rtv) -> "pl.DataFrame":
    """The return lines with qty, once each: key = order line, fwd = FWD B2B Invoice Amt (what AJIO invoiced for the whole order line, whatever
    came back of it), created = Return Created Date, qty = Return QTY."""
    import polars as pl
    r = _frame(rtv)
    if not r.height:
        return pl.DataFrame(schema={"key": pl.Utf8, "fwd": pl.Float64, "created": pl.Datetime("us"), "qty": pl.Float64})
    r = (r.filter(pnum(pl.col("Return QTY")).fill_null(0) > 0)
          .unique(["RETURN ORDER NUMBER", "SELLER SKU"], keep="last", maintain_order=True))
    return r.select(_key("Cust Order No", "SELLER SKU").alias("key"), pnum(pl.col("FWD B2B Invoice Amt")).fill_null(0).alias("fwd"),
                    padate(pl.col("Return Created Date")).alias("created"), pnum(pl.col("Return QTY")).cast(pl.Float64).alias("qty"))


def taken_back(rtv, units: "pl.DataFrame") -> "pl.DataFrame":
    """forward_values with `back`, what each return takes back: the invoice's part of the units that came back, as AJIO's credit note is
    (all 33 returns of the 2-unit and larger lines of 2026 that have a note). units: `key`, `_out` (the units of the line that went out)."""
    import polars as pl
    f = forward_values(rtv).join(units, on="key", how="left", maintain_order="left")
    all_units = pl.max_horizontal(pl.col("_out").fill_null(1), pl.col("qty").sum().over("key"))      # two returns of one piece: once
    return f.with_columns(back=pl.when(pl.col("key").is_null()).then(pl.col("fwd")).otherwise(pl.col("fwd") * pl.col("qty") / all_units))


def _line_key() -> "pl.Expr":
    """The order line of a RAW DATA row: "CUST ORDER NO|SELLER SKU" (null when either is empty: no line to match)."""
    return _text("CUST ORDER NO") + "|" + _text("SELLER SKU")


def ledger_start(ledger_) -> "datetime | None":
    """The date of the SRM ledger's first G4 (DOCDATE, else its clearing date): AJIO's payments of order lines are in the
    ledger from that day on (28 Feb 2026). None when there is no ledger."""
    import polars as pl
    lg = _frame(ledger_)
    if not lg.height or "DT" not in lg.columns:
        return None
    day = lambda c: (pl.col(c).cast(pl.Utf8).str.strip_chars().str.to_datetime("%d.%m.%Y", strict=False, time_unit="us")  # noqa: E731
                     if c in lg.columns else pl.lit(None, dtype=pl.Datetime("us")))
    got = lg.filter(pl.col("DT").cast(pl.Utf8).str.strip_chars() == "G4").select(pl.coalesce(day("DOCDATE"), day("CLEARINGDOCUMENTDATE")).min()).item()
    return got


def file_payment(raw: "pl.DataFrame", rtv, months: set, cancelled: "pl.Series | None" = None) -> "pl.DataFrame":
    """The payment of order months the SRM ledger does not reach, worked out as the owner's monthly files do: the line's
    Invoice Value received, less FWD B2B Invoice Amt of its returns (the part of the units that came back). A statement of what is due, not
    of the bank. cancelled: the units cancelled of each row. A delivered line with no invoice value has no payment we know: empty, not 0."""
    import polars as pl
    gone = cancelled if cancelled is not None else pl.Series([0.0] * raw.height, dtype=pl.Float64)
    units = (raw.select(key=_line_key(), _out=(pl.col("QTY").cast(pl.Float64).fill_null(1) - gone).clip(lower_bound=1))
                .filter(pl.col("key").is_not_null()).group_by("key").agg(pl.col("_out").sum()))
    by_line = (taken_back(rtv, units).filter(pl.col("key").is_not_null()).group_by("key")
                                     .agg(_fwd=pl.col("back").sum(), _whole=pl.col("fwd").max()))
    month = pl.col("ORDER MONTH").is_in(list(months)).fill_null(False)
    hit = month & (pl.col("FINAL STATUS") != "Cancelled").fill_null(True)
    x = raw.with_columns(_k=_line_key()).join(by_line, left_on="_k", right_on="key", how="left", maintain_order="left")
    debit = -pl.col("_fwd").fill_null(0)
    oms_line = hit & (pl.col("SOURCE") == "OMSGuru").fill_null(False)    # no order report: OMSGuru's value, nothing kept on a return
    # what AJIO invoiced for a line that came back stands in its return too
    value = pl.when(pl.col("INVOICE VALUE") > 0).then(pl.col("INVOICE VALUE")).when(pl.col("_whole") > 0).then(pl.col("_whole"))
    return x.with_columns(
        pl.when(hit).then(value).when(month).then(None).otherwise(pl.col("INVOICE PAID")).alias("INVOICE PAID"),
        pl.when(hit).then(pl.when(debit != 0).then(debit)).when(month).then(None).otherwise(pl.col("CREDIT NOTE DEBIT"))
          .alias("CREDIT NOTE DEBIT"),
        pl.when(oms_line).then(pl.when(pl.col("FINAL STATUS") == "Delivered").then(value).otherwise(0.0))
          .when(hit).then(value + debit).when(month).then(None).otherwise(pl.col("NET SETTLEMENT")).alias("NET SETTLEMENT"),
        *[pl.when(month).then(None).otherwise(pl.col(c)).alias(c) for c in ("PAYMENT DATE", "INVOICE TO COME", "CREDIT NOTE TO COME")
          if c in raw.columns],
        pl.when(oms_line).then(pl.lit("As per OMSGuru")).when(hit).then(pl.lit("As per monthly file"))
          .when(month).then(pl.lit("Not Applicable")).otherwise(pl.col("PAYMENT STATUS")).alias("PAYMENT STATUS"),
    ).drop("_k", "_fwd", "_whole")


def monthly_expenses(files: list[tuple[Path, datetime]]) -> dict:
    """Month -> the charges on the EXP sheet of the owner's monthly file (money off, so negative)."""
    import polars as pl

    from ..core.tables import read_excel_text, sheet_names
    out = {}
    for f, month in files:
        sheet = next((s for s in sheet_names(f) if s.strip().lower().startswith("exp")), None)
        if not sheet:
            continue
        e = read_excel_text(f, sheet, engine="openpyxl")
        e = e.rename({c: str(c).strip().upper() for c in e.columns})
        if "AMOUNT" in e.columns:
            out[month] = -abs(float(e.select(pnum(pl.col("AMOUNT")).sum())[0, 0] or 0.0))
    return out


def file_payment_months(raw: "pl.DataFrame", rtv, months: set, charges: dict | None = None) -> "pl.DataFrame":
    """Those months in the cash table (first column `m`): Invoice Value of the month's orders, FWD B2B Invoice Amt of the
    month's returns (the units that came back), the charges of the file's EXP sheet. raw: the order lines by quantity."""
    import polars as pl
    t = (raw.filter(pl.col("ORDER MONTH").is_in(list(months)).fill_null(False))
            .group_by("ORDER MONTH").agg(pl.col("INVOICE PAID").fill_nan(None).sum().alias("Received (G4)"))
            .rename({"ORDER MONTH": "m"}).sort("m"))
    units = (raw.filter((pl.col("FINAL STATUS") != "Cancelled").fill_null(True)).select(key=_line_key(), _out=pl.col("QTY").cast(pl.Float64))
                .filter(pl.col("key").is_not_null()).group_by("key").agg(pl.col("_out").sum()))
    fwd = taken_back(rtv, units).with_columns(m=pl.col("created").dt.truncate("1mo"))
    rev = fwd.filter(pl.col("m").is_in(list(months)).fill_null(False)).group_by("m").agg(_r=pl.col("back").sum())
    exp = pl.DataFrame({"m": list((charges or {}).keys()), "_e": list((charges or {}).values())},
                       schema={"m": pl.Datetime("us"), "_e": pl.Float64})
    return (t.with_columns(pl.col("m").cast(pl.Datetime("us")))
             .join(rev, on="m", how="left", maintain_order="left").join(exp, on="m", how="left", maintain_order="left")
             .select("m", "Received (G4)", (-pl.col("_r").fill_null(0)).alias("Reversed (IC)"),
                     pl.col("_e").fill_null(0).alias("Other (EXP sheet)")))


def payment_match(raw: "pl.DataFrame", ledger_, table: "pl.DataFrame") -> list[tuple[str, float]]:
    """From the bank (KP) to NET SETTLEMENT in RAW DATA, step by step: every rupee named."""
    import polars as pl
    lg = ledger(ledger_)
    both = pl.col("DT").is_in(["G4", "IC"])
    total = lambda df, c: float(df.select(pl.col(c).cast(pl.Float64).fill_nan(None).sum()).item() or 0.0)  # noqa: E731
    paid = total(table, "Bank Paid (KP)")
    cleared_unpaid = total(table, "Difference")
    charges = total(lg.filter(pl.col("paid").is_not_null() & ~both & (pl.col("DT") != "KP").fill_null(True)), "amt")
    open_lines = total(lg.filter(pl.col("paid").is_null() & both), "amt")
    to_come = total(raw, "INVOICE TO COME")
    whole = total(lg.filter(both), "amt")
    file_lines = total(raw.filter(pl.col("PAYMENT STATUS") == "As per monthly file"), "NET SETTLEMENT")
    on_lines = total(raw, "NET SETTLEMENT")
    return [("Bank paid (KP), all months", paid),
            ("Cleared in the ledger, bank payment still to come", cleared_unpaid),
            ("Add back: charges in the ledger, no order line (TOT, GST retention, other)", -charges),
            ("Not cleared yet in the ledger (G4 + IC)", open_lines),
            ("= G4 + IC, the whole ledger", whole),
            ("Order months before the ledger: as per the monthly files", file_lines),
            ("Less: invoices of these orders AJIO has not paid yet (less their credit notes)", -to_come),
            ("G4 + IC of those months' invoices, already in the line above", on_lines + to_come - file_lines - whole),
            ("= NET SETTLEMENT in RAW DATA = Net Received in MONTH WISE", on_lines)]


# ------------------------------------------------------------------ Polars (docs/libraries/06-polars.md)
def _pl():
    import polars as pl
    return pl


def padate(e: "pl.Expr") -> "pl.Expr":
    """adate() in Polars: AJIO's "Wed Sep 30 23:21:44 IST 2026" as a datetime; anything else -> null."""
    pl = _pl()
    return e.cast(pl.Utf8).str.replace(" IST", "", literal=True).str.to_datetime(AJIO_FMT, strict=False, time_unit="us")


def _frame(df) -> "pl.DataFrame":
    pl = _pl()
    return pl.DataFrame() if df is None else df


def _key(order: str, sku: str) -> "pl.Expr":
    """The order line: "Cust Order No|Seller SKU" (empty when either is)."""
    pl = _pl()
    return pl.col(order).str.strip_chars() + "|" + pl.col(sku).str.strip_chars()


def _text(c: str) -> "pl.Expr":
    """A matching key: the text without outer spaces; an empty cell stays null, so it matches nothing (a blank invoice
    number is no invoice: it must not join a blank ledger REFERENCE and share its money)."""
    pl = _pl()
    t = pl.col(c).cast(pl.Utf8).str.strip_chars()
    return pl.when(t != "").then(t)


def jio_skus(orders) -> "pl.DataFrame":
    """JioCode (`_jio`) -> the Seller SKU (`_named`) the order lines sell under it. A JioCode is one size of one listing; one that stands
    under two SKUs names neither."""
    pl = _pl()
    o = _frame(orders)
    if not {"JioCode", "Seller SKU"} <= set(o.columns):
        return pl.DataFrame(schema={"_jio": pl.Utf8, "_named": pl.Utf8})
    return (o.select(_jio=pclean_id(_text("JioCode")), _named=_text("Seller SKU")).drop_nulls().unique(maintain_order=True)
             .filter(pl.len().over("_jio") == 1))


def with_skus(rtv, orders) -> "pl.DataFrame":
    """The RTV lines, an empty SELLER SKU filled by the line's JioCode from the order lines. AJIO sends the returns of its newer listings
    without a SKU (29 Dec 2026: 29 returns since 7 Dec), and a return with none meets no order line: 25 of those orders stood as Delivered."""
    pl = _pl()
    r = _frame(rtv)
    if not r.height or not {"JioCode", "SELLER SKU"} <= set(r.columns):
        return r
    return (r.with_columns(_jio=pclean_id(_text("JioCode"))).join(jio_skus(orders), on="_jio", how="left", maintain_order="left")
             .with_columns(pl.when(_text("SELLER SKU").is_null()).then("_named").otherwise("SELLER SKU").alias("SELLER SKU"))
             .drop("_jio", "_named"))


def without_called_off(r: "pl.DataFrame") -> "pl.DataFrame":
    """The RTV lines without the older copies of a return called off since: its newest copy has Return QTY 0 and no Return Status, an
    older file still 1 (audit, 25 Dec 2026). A 0 with a status is a return that did come: its copies stay."""
    pl = _pl()
    line = ["RETURN ORDER NUMBER", "SELLER SKU"]
    if not r.height or not {*line, "Return QTY", "Return Status"} <= set(r.columns):
        return r
    off = (pnum(pl.col("Return QTY")).fill_null(0) == 0) & (_text("Return Status").fill_null("") == "")
    newest = pl.int_range(pl.len()).reverse().over(line) == 0
    return r.filter(pl.col("RETURN ORDER NUMBER").is_null() | newest | ~off.last().over(line))


def windowed_rtv(rtv, month_of_key: "pl.DataFrame", all_returns: bool = False) -> "pl.DataFrame":
    """The RTV (return sheet) lines dated (Return Created Date) from their order line's order month's 1st to the next
    month's 14th (owner, 16 Nov 2026: a month's returns and RTO come from the return sheet, within that window).
    month_of_key: `key` ("Cust Order No|Seller SKU") -> `_om` (order month). A line of no known order line is left out.
    The lines keep their columns plus `key` and `created`. all_returns: no last day (myntra.raw_data_pl)."""
    pl = _pl()
    r = without_called_off(_frame(rtv))
    if not r.height:
        return r
    om = month_of_key.unique("key", keep="last", maintain_order=True)
    return (r.with_columns(key=_key("Cust Order No", "SELLER SKU"), created=padate(pl.col("Return Created Date")))
             .join(om, on="key", how="inner", maintain_order="left")
             .filter((pl.col("created") >= pl.col("_om"))
                     & (pl.lit(all_returns) | (pl.col("created") < pl.col("_om").dt.offset_by("1mo").dt.offset_by("14d"))))
             .drop("_om"))


def debits(ic: "pl.DataFrame", rtv) -> "pl.DataFrame":
    """The IC lines (`_inv` the invoice, `amt`, PONO) on the order line that came back: `_inv`, `key` -> `own`. An IC's PONO is the
    return's Delivery Challan No (4,871 of 4,876 IC of Mar to Nov 2026; the other five are money taken back a second time). A challan of
    several lines is shared by their Credit Note Value; the FWD B2B Invoice Amt of a returned piece stands in where the notes do not add
    up to the IC (a return report saved before AJIO wrote the note). Every return counts here, whatever the sale report's window."""
    pl = _pl()
    r, line = _frame(rtv), ["RETURN ORDER NUMBER", "SELLER SKU"]
    if not r.height or "Delivery Challan No" not in r.columns or "PONO" not in ic.columns:
        return pl.DataFrame(schema={"_inv": pl.Utf8, "key": pl.Utf8, "own": pl.Float64})
    amount = lambda c: (pnum(pl.col(c)).fill_null(0).clip(lower_bound=0) if c in r.columns else pl.lit(0.0))  # noqa: E731
    of = (r.with_columns(_ch=pclean_id(_text("Delivery Challan No")), key=_key("Cust Order No", "SELLER SKU"))
           .filter(pl.col("_ch").is_not_null() & pl.col("key").is_not_null()).unique([*line, "_ch"], keep="last", maintain_order=True)
           .with_columns(_note=amount("Credit Note Value"),
                         _fwd=pl.when(pnum(pl.col("Return QTY")) > 0).then(amount("FWD B2B Invoice Amt")).otherwise(0.0))
           .group_by("_ch", "key", maintain_order=True).agg(pl.col("_note").sum(), pl.col("_fwd").max()))
    x = (ic.with_columns(_ch=pclean_id(_text("PONO"))).with_row_index("_ic").join(of, on="_ch", how="inner", maintain_order="left")
           .with_columns(_short=pl.col("_note").sum().over("_ic") < -pl.col("amt") - 1)
           .with_columns(_w=pl.when((pl.col("_note") > 0) | ~pl.col("_short")).then("_note").otherwise("_fwd"))
           .with_columns(_all=pl.col("_w").sum().over("_ic"), _lines=pl.len().over("_ic")))
    part = pl.when(pl.col("_all") > 0).then(pl.col("_w") / pl.col("_all")).otherwise(1 / pl.col("_lines"))
    return x.group_by("_inv", "key", maintain_order=True).agg(own=(pl.col("amt") * part).sum())


def returned_value(rtv) -> "pl.DataFrame":
    """Order line `key` -> `_fwd`: what AJIO invoiced for a piece that came back (FWD B2B Invoice Amt)."""
    pl = _pl()
    return forward_values(rtv).filter(pl.col("key").is_not_null()).group_by("key").agg(_fwd=pl.col("fwd").max())


def ledger(ledger_, today: "date | None" = None) -> "pl.DataFrame":
    """ledger_lines() in Polars: the ledger's lines once each; amt: money to us is positive; paid: the clearing date, whichever copy
    of the line has it (an older file does not know yet that the line was cleared). AJIO clears invoices for its next payout days
    ahead (25 Dec 2026: 222 lines dated 28 Dec): a clearing date after today is no payment yet."""
    pl = _pl()
    lg, key = _frame(ledger_), ["DT", "REFERENCE", "DOCNO", "AMOUNT"]
    return (lg.with_columns(amt=-pnum(pl.col("AMOUNT")).fill_null(0),
                            paid=pl.col("CLEARINGDOCUMENTDATE").str.strip_chars().str.to_datetime("%d.%m.%Y", strict=False, time_unit="us"))
              .with_columns(paid=pl.col("paid").max().over(key)).unique(key, keep="first", maintain_order=True)
              .with_columns(paid=pl.when(pl.col("paid").dt.date() <= (today or date.today())).then("paid")))


def invoiced(d: "pl.DataFrame") -> "pl.DataFrame":
    """d with INVOICE VALUE filled where the month's order report was saved before AJIO made the invoice (0): the line's Total Value. The two
    are the same on 14,208 of the 14,212 invoiced lines of March to November 2026, and the other 4 had a piece cancelled or a rounding of 2 paise.
    Only when the G4 of the whole invoice is then right: a piece cancelled out of a parcel also stands at 0, and AJIO pays less for that one.
    Until 29 Dec 2026 such delivered lines (141 of June to August, Rs 62,344) had no SHOULD GET, so the payment list left their money out."""
    pl = _pl()
    value = pl.col("INVOICE VALUE").fill_null(0).clip(lower_bound=0)
    bare = pl.col("_live") & (value == 0) & (pl.col("_total") > 0).fill_null(False)
    whole = pl.when(bare).then(pl.col("_total")).when("_live").then(value).otherwise(0.0).sum().over("_inv")
    right = ((pl.col("g_amt") - whole * (1 - AJIO_TDS)).abs() < 1).fill_null(False)
    return d.with_columns(pl.when(bare & right).then(pl.col("_total").round(2)).otherwise(pl.col("INVOICE VALUE")).alias("INVOICE VALUE"))


def moved_on(o: "pl.DataFrame", m: "pl.DataFrame") -> "pl.DataFrame":
    """The order report's lines with the Invoice Value, status and invoice number of the owner's monthly file `m` where the report was saved
    before AJIO invoiced the line (value 0) and the file has a value. On the 1,486 lines of Aug-25 with a value in both, both are the same;
    its last 44 lines stood at "New" and 0, so 22 delivered ones counted as sold for nothing and 21 returns as a loss (until 29 Dec 2026)."""
    pl = _pl()
    cols = ["Invoice Value", "Status", "Seller Invoice No"]
    for c in [*cols, "Cancelled Qty", "Order Qty"]:
        if c not in o.columns:
            o = o.with_columns(pl.lit(None, dtype=pl.Utf8).alias(c))
    late = (m.filter(pnum(pl.col("Invoice Value")) > 0).unique("key", keep="last").select("key", *[pl.col(c).alias(f"_m.{c}") for c in cols]))
    x = o.join(late, on="key", how="left", maintain_order="left")
    out = (pnum(pl.col("Cancelled Qty")).fill_null(0) >= pnum(pl.col("Order Qty")).fill_null(1)) | (_text("Status").str.to_lowercase() == "cancelled")
    take = (pnum(pl.col("Invoice Value")).fill_null(0) <= 0) & pl.col("_m.Invoice Value").is_not_null() & ~out.fill_null(False)
    return x.with_columns(*[pl.when(take).then(pl.coalesce(f"_m.{c}", c)).otherwise(pl.col(c)).alias(c) for c in cols]).drop([f"_m.{c}" for c in cols])


def reports_reach(orders, rtv) -> "datetime | None":
    """The latest day the order and return (RTV) reports reach (Cust Order Date / Return Created Date): the date of the
    newest of these files, so "no return line since" is known up to it. None when no date is readable."""
    pl = _pl()
    got = [df.select(padate(pl.col(c)).dt.truncate("1d").max()).item()
           for df, c in ((orders, "Cust Order Date"), (rtv, "Return Created Date"))
           if df is not None and len(df) and c in df.columns]
    got = [d for d in got if d is not None]
    return max(got) if got else None


def raw_data(orders, rtv, ledger_, master, category_of_design: dict[str, str] | None = None, monthly=None,
             *, all_returns: bool = False) -> "pl.DataFrame":
    """One row per order line (order report, then lines only the owner's monthly files have) with its final status,
    return and payment (G4 / IC by invoice)."""
    pl = _pl()
    o = (_frame(orders).with_columns(key=_key("Cust Order No", "Seller SKU"))
         .unique("key", keep="last", maintain_order=True).with_columns(_source=pl.lit("Order report")))
    m = _frame(monthly)
    if m.height:                                                     # lines only the owner's monthly files have
        extra = m.with_columns(key=_key("Cust Order No", "Seller SKU"))
        o = moved_on(o, extra)
        extra = extra.filter(~pl.col("key").is_in(o["key"].implode(), nulls_equal=True))
        # the same design's Description from the order report
        names = (o.drop_nulls(["Seller Style Code", "Description"]).unique("Seller Style Code", keep="first", maintain_order=True)
                  .select("Seller Style Code", pl.col("Description").alias("_desc")))
        extra = (extra.drop("Description", strict=False).join(names, on="Seller Style Code", how="left", maintain_order="left")
                      .rename({"_desc": "Description"}).with_columns(_source=pl.lit("Monthly file")))
        o = pl.concat([o, extra], how="diagonal_relaxed")
    for c in ["Brand", "Description", "FWD Carrier", "FWD Shipment Date", "SLA Status", "Fulfillment Type", "Listing MRP",
              "Selling Price", "Invoice Value", "Order Qty", "JioCode", "Seller Style Code", "Seller Invoice No", "FWD Seller Order NO",
              "FWD AWB", "Pickup Timestamp", "Total Value"]:
        if c not in o.columns:
            o = o.with_columns(pl.lit(None, dtype=pl.Utf8).alias(c))
    o = o.with_row_index("_row")

    r_all = windowed_rtv(rtv, o.select("key", _om=padate(pl.col("Cust Order Date")).dt.truncate("1mo")), all_returns)
    if r_all.height:
        # one return per order line: an RTO first, then one with qty, then the latest
        r = (r_all.with_columns(qty=pnum(pl.col("Return QTY")).fill_null(0), is_rto=pl.col("Return Type") == "RTO",
                                note=pnum(pl.col("Credit Note Value")).fill_null(0) if "Credit Note Value" in r_all.columns else pl.lit(0.0))
                  .sort(["key", "is_rto", "qty", "created"], descending=[False, True, True, True], nulls_last=True, maintain_order=True)
                  .unique("key", keep="first", maintain_order=True)
                  .select("key", *[pl.col(c).alias(f"r.{c}") for c in ["Return Type", "qty", "note", "created", "Cust Return Reason",
                                                                         "RETURN ORDER NUMBER", "Return Status", "Credit Note Number"]]))
    else:
        r = pl.DataFrame({"key": []}, schema={"key": pl.Utf8}).with_columns(
            *[pl.lit(None, dtype=pl.Utf8).alias(f"r.{c}") for c in ["Return Type", "Cust Return Reason", "RETURN ORDER NUMBER",
                                                                    "Return Status", "Credit Note Number"]],
            pl.lit(None, dtype=pl.Float64).alias("r.qty"), pl.lit(None, dtype=pl.Float64).alias("r.note"), pl.lit(None, dtype=pl.Datetime("us")).alias("r.created"))

    am = (_frame(master).filter(pl.col("Channel Name").str.to_uppercase().str.starts_with("AJIO"))
          .unique("Channel Listing SKU Code", keep="first", maintain_order=True)
          .select(pl.col("Channel Listing SKU Code").alias("_sku"),
                  *[pl.col(c).alias(f"m.{c}") for c in ["MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "Brand"]]))
    x = (o.with_columns(_sku=pl.col("Seller SKU").str.strip_chars())
          .join(am, on="_sku", how="left", maintain_order="left")
          .join(r, on="key", how="left", maintain_order="left"))
    titles = {d: d.title() for d in x["Description"].drop_nulls().unique().to_list()}   # pandas' str.title exactly
    cats = category_of_design or {}
    day = padate(pl.col("Cust Order Date")).dt.truncate("1d")
    as_of = reports_reach(o, rtv)
    st0 = pl.col("Status").str.strip_chars().str.to_lowercase()
    # a status is as old as its file (the order report of a month is saved once): Shipped long before the day the order and
    # return reports reach, with no RTV line since, was delivered. Dated by the reports, not the run date: the same files
    # give the same statuses whenever the report is built.
    # The same holds for a line the order report left at PO created / Ready to ship though AJIO's shipment date shows it went
    # out (the order report row of a multi-item order is not always moved on): shipped, then delivered. That date is the label's, so an
    # order AJIO never invoiced and no courier picked up did not go out.
    left = _text("Seller Invoice No").is_not_null() | padate(pl.col("Pickup Timestamp")).is_not_null()
    went = (st0 == "shipped") | (st0.is_in(sorted(NOT_MOVED)) & padate(pl.col("FWD Shipment Date")).is_not_null() & left)
    stale = (((pl.lit(as_of) - day).dt.total_days() > SHIPPED_DAYS).fill_null(False) if as_of is not None
             else pl.lit(False)) & went.fill_null(False)
    # a piece cancelled out of a parcel whose other pieces went out carries the parcel's status: its own Cancelled Qty decides
    # (Oct and Nov 2026: 26 lines, each with no invoice value and no pickup)
    if "Cancelled Qty" not in x.columns:
        x = x.with_columns(pl.lit(None, dtype=pl.Utf8).alias("Cancelled Qty"))
    gone = (pnum(pl.col("Cancelled Qty")) >= pnum(pl.col("Order Qty")).fill_null(1)) & (pnum(pl.col("Cancelled Qty")) > 0)
    st = pl.when(gone.fill_null(False)).then(pl.lit("cancelled")).when(stale).then(pl.lit("delivered")).otherwise(st0)
    # a return AJIO gave a credit note for did come back, also where its Return QTY is 0 (6 lines of Mar to Nov 2026)
    rtype, rqty = pl.col("r.Return Type"), pl.max_horizontal(pl.col("r.qty").fill_null(0), pl.col("r.note").fill_null(0))
    final = (pl.when(rtype == "RTO").then(pl.lit("RTO"))
               .when(rtype.is_in(sorted(CUSTOMER)) & (rqty > 0)).then(pl.lit("Customer Return"))
               .when(st == "cancelled").then(pl.lit("Cancelled"))
               .when(st == "delivered").then(pl.lit("Delivered"))
               .otherwise(pl.lit("In Transit")))
    x = x.with_columns(_final=final, _stale=stale, _qty=pnum(pl.col("Order Qty")).fill_null(1), _sp=pnum(pl.col("Selling Price")))
    ret = pl.col("_final").is_in(["Customer Return", "RTO"])
    d = x.select(
        day.alias("ORDER DATE"), day.dt.truncate("1mo").alias("ORDER MONTH"),
        pl.col("Cust Order No").alias("CUST ORDER NO"), pl.col("FWD Seller Order NO").alias("SELLER ORDER NO"),
        pl.col("Seller Invoice No").alias("SELLER INVOICE NO"), pl.col("JioCode").alias("JIOCODE"),
        pl.col("Seller Style Code").alias("SELLER STYLE CODE"), pl.col("_sku").alias("SELLER SKU"),
        *[pl.col(f"m.{c}").alias(c) for c in ["MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO"]],
        pl.coalesce(pl.col("Brand"), pl.col("m.Brand"), pl.lit("Not Mapped")).alias("BRAND"),
        pl.coalesce(pl.col("m.DESIGN-NO").replace_strict(cats, default=None, return_dtype=pl.Utf8) if cats else pl.lit(None, dtype=pl.Utf8),
                    pl.col("Description").replace_strict(titles, default=None, return_dtype=pl.Utf8) if titles else pl.lit(None, dtype=pl.Utf8),
                    pl.lit("Not Mapped")).alias("CATEGORY"),
        pl.col("Description").alias("DESCRIPTION"), pl.col("_qty").alias("QTY"), pnum(pl.col("Listing MRP")).alias("MRP"),
        pl.col("_sp").alias("SELLING PRICE"), (pl.col("_sp") * pl.col("_qty")).alias("SALE VALUE"),
        pnum(pl.col("Invoice Value")).alias("INVOICE VALUE"), pl.col("Fulfillment Type").alias("FULFILLMENT TYPE"),
        pl.col("Status").alias("PORTAL ORDER STATUS"), pl.col("_source").alias("SOURCE"), pl.col("_stale").alias("STALE SHIPPED"),
        pl.col("_final").alias("FINAL STATUS"), rtype.alias("RETURN TYPE"),
        pl.when(ret).then(pl.col("r.Cust Return Reason").fill_null("")).otherwise(pl.lit("")).alias("REASON"),
        pl.col("r.RETURN ORDER NUMBER").alias("RETURN ORDER NUMBER"), pl.col("r.Return Status").alias("RETURN STATUS"),
        pl.col("r.created").dt.truncate("1d").alias("RETURN CREATED DATE"),
        pl.col("r.created").dt.truncate("1d").dt.truncate("1mo").alias("RETURN MONTH"),
        pl.col("r.Credit Note Number").alias("CREDIT NOTE NUMBER"), pl.col("FWD Carrier").alias("COURIER"),
        padate(pl.col("FWD Shipment Date")).dt.truncate("1d").alias("SHIPMENT DATE"), pl.col("SLA Status").alias("SLA STATUS"),
        pclean_id(_text("FWD AWB")).str.to_uppercase().alias("FWD AWB"), padate(pl.col("Pickup Timestamp")).dt.truncate("1d").alias("PICKUP DATE"),
        "key", "_row",
        # what AJIO invoices for the pieces not cancelled; Invoice Value is the same figure once the invoice is made
        _total=pnum(pl.col("Total Value")) * (1 - (pnum(pl.col("Cancelled Qty")).fill_null(0) / pl.col("_qty")).clip(0, 1)),
    )
    # payments by invoice number: G4 posted, received once cleared (REFERENCE), IC reversed (through the DOCNO of the G4)
    lg = ledger(ledger_) if ledger_ is not None and len(ledger_) else None
    if lg is not None:
        lg = lg.with_columns(*[_text(c).alias(c) for c in ("REFERENCE", "DOCNO", "INVOICE REFERENCE NUMBER")])
        received, ic = lg.filter(pl.col("DT") == "G4"), lg.filter(pl.col("DT") == "IC")
        # an invoice is paid when all of it is cleared
        g4 = (received.group_by("REFERENCE").agg(g_amt=pl.col("amt").sum(), g_paid=pl.col("paid").max(), g_open=pl.col("paid").is_null().any())
                      .with_columns(g_paid=pl.when(~pl.col("g_open")).then("g_paid")).rename({"REFERENCE": "_inv"}))
        invoice_of = received.unique("DOCNO", keep="first", maintain_order=True).select(
            pl.col("DOCNO").alias("INVOICE REFERENCE NUMBER"), pl.col("REFERENCE").alias("_inv"))
        ic = ic.join(invoice_of, on="INVOICE REFERENCE NUMBER", how="inner")
        d = (d.with_columns(_inv=_text("SELLER INVOICE NO"), _sale=pl.col("SALE VALUE").fill_null(0).clip(lower_bound=0),
                            _live=(pl.col("FINAL STATUS") != "Cancelled").fill_null(True))
              .join(g4, on="_inv", how="left", maintain_order="left")
              .join(ic.group_by("_inv").agg(rev=pl.col("amt").sum()), on="_inv", how="left", maintain_order="left")
              .join(debits(ic, rtv), on=["_inv", "key"], how="left", maintain_order="left")
              .join(returned_value(rtv), on="key", how="left", maintain_order="left"))
        d = invoiced(d).with_columns(_val=pl.col("INVOICE VALUE").fill_null(0).clip(lower_bound=0))
        # AJIO's invoice amount of a piece that came back stands in its return, also when the order report gives the line no value
        d = d.with_columns(_val=pl.when((pl.col("_val") == 0) & (pl.col("QTY") == 1)).then(pl.col("_fwd").fill_null(0)).otherwise(pl.col("_val")))
        # the G4 is the Invoice Value of the lines AJIO invoiced less its TDS, so those get their own. What is over belongs to the lines the
        # order report gives no value (0: its row was not moved on), by sale value; nothing over: AJIO never invoiced them, no part.
        # A cancelled line was never paid
        some = lambda e: e.sum().over("_inv")  # noqa: E731
        own = pl.when("_live").then(pl.col("_val") * (1 - AJIO_TDS)).otherwise(0.0)
        bare = pl.when(pl.col("_live") & (pl.col("_val") == 0)).then(1.0).otherwise(0.0)
        d = d.with_columns(_own=own, _bare=bare, _bare_sale=bare * pl.col("_sale"))
        d = d.with_columns(_known=some(pl.col("_own")), _bares=some(pl.col("_bare")), _bare_sales=some(pl.col("_bare_sale")), _n=pl.len().over("_inv"))
        over = pl.col("g_amt") - pl.col("_known")
        split = (pl.col("_bares") > 0) & (over > pl.max_horizontal(pl.lit(1.0), pl.col("_known") * 0.005))
        of_bare = pl.when(pl.col("_bare_sales") > 0).then(pl.col("_bare_sale") / pl.col("_bare_sales")).otherwise(pl.col("_bare") / pl.col("_bares"))
        d = d.with_columns(_g4=pl.when(split).then(pl.col("_own") + over * of_bare)
                           .when(pl.col("_known") > 0).then(pl.col("g_amt") * (pl.col("_own") / pl.col("_known"))).otherwise(pl.col("g_amt") / pl.col("_n")))
        # an IC of a return no report has (money taken back a second time): on the invoice's returned lines, else on what it paid
        back = pl.when(pl.col("FINAL STATUS").is_in(["Customer Return", "RTO"])).then(pl.col("_g4")).otherwise(0.0)
        d = d.with_columns(_rest=pl.col("rev") - some(pl.col("own").fill_null(0)), _back=back)
        d = d.with_columns(_backs=some(pl.col("_back")), _paid=some(pl.col("_g4")))
        rest = pl.when(pl.col("_rest").abs() < 0.005).then(0.0).otherwise(
            pl.col("_rest") * pl.when(pl.col("_backs") > 0).then(pl.col("_back") / pl.col("_backs"))
                                .when(pl.col("_paid") > 0).then(pl.col("_g4") / pl.col("_paid")).otherwise(1 / pl.col("_n")))
        debit = pl.col("own").fill_null(0) + rest
        d = d.with_columns(_ic=pl.when(debit != 0).then(debit), _open=pl.col("g_open").fill_null(False))
        posted = pl.col("_g4") + pl.col("_ic").fill_null(0)
        d = d.with_columns(**{"INVOICE PAID": pl.when(~pl.col("_open")).then("_g4"), "PAYMENT DATE": pl.col("g_paid"),
                              "CREDIT NOTE DEBIT": pl.when(~pl.col("_open")).then("_ic"), "NET SETTLEMENT": pl.when(~pl.col("_open")).then(posted),
                              "INVOICE TO COME": pl.when("_open").then(posted), "CREDIT NOTE TO COME": pl.when("_open").then("_ic")})
    else:
        d = d.with_columns(*[pl.lit(None, dtype=pl.Float64).alias(c) for c in ["INVOICE PAID", "CREDIT NOTE DEBIT", "NET SETTLEMENT",
                                                                               "INVOICE TO COME", "CREDIT NOTE TO COME"]],
                           pl.lit(None, dtype=pl.Datetime("us")).alias("PAYMENT DATE"))
    d = d.with_columns(**{"PAYMENT STATUS": pl.when(pl.col("INVOICE PAID").is_not_null()).then(pl.lit("Settled"))
                          .when(pl.col("INVOICE TO COME").is_not_null()).then(pl.lit(TO_COME))
                          .when(pl.col("FINAL STATUS").is_in(["Delivered", "Customer Return"])).then(pl.lit("Payment Pending"))
                          .otherwise(pl.lit("Not Applicable"))})
    cols = ["ORDER DATE", "ORDER MONTH", "CUST ORDER NO", "SELLER ORDER NO", "SELLER INVOICE NO", "JIOCODE", "SELLER STYLE CODE",
            "SELLER SKU", "MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "BRAND", "CATEGORY", "DESCRIPTION", "QTY", "MRP",
            "SELLING PRICE", "SALE VALUE", "INVOICE VALUE", "FULFILLMENT TYPE", "PORTAL ORDER STATUS", "SOURCE", "STALE SHIPPED",
            "FINAL STATUS", "RETURN TYPE", "REASON", "RETURN ORDER NUMBER", "RETURN STATUS", "RETURN CREATED DATE", "RETURN MONTH",
            "CREDIT NOTE NUMBER", "COURIER", "SHIPMENT DATE", "FWD AWB", "PICKUP DATE", "SLA STATUS", "INVOICE PAID", "PAYMENT DATE",
            "CREDIT NOTE DEBIT", "NET SETTLEMENT", "INVOICE TO COME", "CREDIT NOTE TO COME", "PAYMENT STATUS"]
    d = d.sort(["ORDER DATE", "CUST ORDER NO", "_row"], nulls_last=True).select(cols)
    return d


def not_picked_up(raw: "pl.DataFrame") -> "pl.Expr":
    """The lines of the order report still with us: its status is before Shipped and no courier picked the parcel up. The shipment date
    says nothing (AJIO fills it when the label is made), and the status alone neither: it can stay at PO created after the pickup."""
    pl = _pl()
    if "PICKUP DATE" not in raw.columns:
        return pl.lit(False)
    return (_text("PORTAL ORDER STATUS").str.to_lowercase().is_in(sorted(NOT_MOVED)) & pl.col("PICKUP DATE").is_null()
            & (pl.col("SOURCE") == "Order report")).fill_null(False)


def unmatched_ledger(raw: "pl.DataFrame", ledger_) -> "pl.DataFrame":
    """The ledger lines (ledger()) on no order line of raw: a G4 whose REFERENCE is blank or no SELLER INVOICE NO here, an
    IC whose INVOICE REFERENCE NUMBER is no such G4's DOCNO. Their money is left out of NET SETTLEMENT; the INPUT LOG
    names them."""
    pl = _pl()
    lg = ledger(ledger_).with_columns(*[_text(c).alias(c) for c in ("REFERENCE", "DOCNO", "INVOICE REFERENCE NUMBER")])
    invoices = raw.select(_text("SELLER INVOICE NO").alias("i"))["i"].drop_nulls().unique().implode()
    g4 = lg.filter(pl.col("DT") == "G4")
    on_orders = g4.filter(pl.col("REFERENCE").is_in(invoices))["DOCNO"].drop_nulls().unique().implode()
    return pl.concat([g4.filter(~pl.col("REFERENCE").is_in(invoices).fill_null(False)),
                      lg.filter((pl.col("DT") == "IC") & ~pl.col("INVOICE REFERENCE NUMBER").is_in(on_orders).fill_null(False))])


def returned_units(raw: "pl.DataFrame", rtv, all_returns: bool = False) -> "pl.Series":
    """Units returned per row of raw: the Return QTY of the line's return orders, each once; no more than the row holds
    (a replacement can come back again)."""
    pl = _pl()
    keys = raw.select(_line_key().alias("key"), pl.col("ORDER MONTH").cast(pl.Datetime("us")).alias("_om"),
                      pl.col("QTY").cast(pl.Float64).alias("_q"))
    r = windowed_rtv(rtv, keys.select("key", "_om"), all_returns)
    if not r.height:
        return pl.Series("units", [0.0] * raw.height, dtype=pl.Float64)
    units = (r.filter(pnum(pl.col("Return QTY")).fill_null(0) > 0)
              .unique(["RETURN ORDER NUMBER", "SELLER SKU"], keep="last", maintain_order=True)
              .filter(pl.col("key").is_not_null())
              .group_by("key").agg(_u=pnum(pl.col("Return QTY")).sum()))
    got = keys.join(units, on="key", how="left", maintain_order="left")
    return got.select(pl.min_horizontal(pl.col("_u").fill_null(0).cast(pl.Float64), pl.col("_q")).alias("units"))["units"]


def cancelled_units(raw: "pl.DataFrame", orders) -> "pl.Series":
    """Units cancelled per row of raw: Cancelled Qty of the order report (the newest file's line)."""
    import polars as pl
    o = _frame(orders)
    if not o.height or "Cancelled Qty" not in o.columns:
        return pl.Series("units", [0.0] * raw.height, dtype=pl.Float64)
    o = (o.with_columns(key=_key("Cust Order No", "Seller SKU")).unique("key", keep="last", maintain_order=True)
          .filter(pl.col("key").is_not_null()).select("key", _c=pnum(pl.col("Cancelled Qty")).fill_null(0)))
    got = raw.select(_line_key().alias("key")).join(o, on="key", how="left", maintain_order="left")
    return got["_c"].fill_null(0).cast(pl.Float64).alias("units")


RETURN_COLS = ["REASON", "RETURN TYPE", "RETURN ORDER NUMBER", "RETURN STATUS", "RETURN CREATED DATE", "RETURN MONTH", "CREDIT NOTE NUMBER"]
RAW_COLS = ["ORDER DATE", "ORDER MONTH", "SOURCE", "OMS STATUS", "CUST ORDER NO", "SELLER ORDER NO", "SELLER INVOICE NO", "JIOCODE",
            "SELLER STYLE CODE", "SELLER SKU", "MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "BRAND", "CATEGORY",
            "DESCRIPTION", "QTY", "MRP", "SELLING PRICE", "SALE VALUE", "INVOICE VALUE", "FULFILLMENT TYPE",
            "PORTAL ORDER STATUS", "FINAL STATUS", "RETURN TYPE", "REASON", "RETURN ORDER NUMBER", "RETURN STATUS",
            "RETURN CREATED DATE", "RETURN MONTH", "CREDIT NOTE NUMBER", "COURIER", "SHIPMENT DATE", "SLA STATUS",
            "INVOICE PAID", "PAYMENT DATE", "CREDIT NOTE DEBIT", "NET SETTLEMENT", "INVOICE TO COME", "PAYMENT STATUS"]
MONEY = {"MRP", "SELLING PRICE", "SALE VALUE", "INVOICE VALUE", "INVOICE PAID", "CREDIT NOTE DEBIT", "NET SETTLEMENT", "INVOICE TO COME",
         "CREDIT NOTE TO COME"}


def report(raw: "pl.DataFrame", ledger_, input_log: list, file_months: "pl.DataFrame | None" = None) -> Report:
    import polars as pl

    from .workbook import present
    have_pay = bool(present(raw["NET SETTLEMENT"]).any())
    pay_months = None
    if ledger_ is not None and len(ledger_):
        lg = (ledger(ledger_).with_columns(m=pl.col("paid").dt.truncate("1mo"))
                .filter(pl.col("m").is_not_null() & pl.col("DT").is_not_null()))
        t = lg.group_by("m", "DT").agg(pl.col("amt").sum()).pivot(on="DT", index="m", values="amt").fill_null(0).sort("m")
        dts = [c for c in t.columns if c != "m"]
        for c in ("G4", "IC"):
            if c not in dts:
                t = t.with_columns(pl.lit(0.0).alias(c))
        others = sorted(c for c in dts if c not in ("G4", "IC"))
        t = t.select("m", pl.col("G4").alias("Received (G4)"), pl.col("IC").alias("Reversed (IC)"),
                     *[pl.col(c).alias(f"Other ({c})") for c in others])
        # KP = the bank payment itself
        bank = (t.select("m", (-pl.col("Other (KP)")).alias("Bank Paid (KP)")) if "Other (KP)" in t.columns
                else t.select("m", pl.lit(0.0).alias("Bank Paid (KP)")))
        t = t.drop("Other (KP)", strict=False)
        if file_months is not None and file_months.height:        # before the ledger: as the owner's monthly files
            # a month the ledger has keeps the ledger's own row (cash by payment date); the monthly-file figures fill
            # only the months the ledger does not reach
            fm = file_months.with_columns(pl.col("m").cast(pl.Datetime("us")))
            shadowed = fm.filter(pl.col("m").is_in(t["m"].to_list()))
            if shadowed.height:
                input_log.append(["Cash table: ledger month kept", "-", ", ".join(f"{m:%b-%y}" for m in shadowed["m"].to_list()), "-", "-",
                                  None, None, "the ledger has payments in these months, so the cash table shows them; the monthly-file "
                                  "figures of these order months are in MONTH WISE and RAW DATA only"])
            names = list(fm.columns) + [c for c in t.columns if c not in fm.columns]
            t = (pl.concat([fm.filter(~pl.col("m").is_in(t["m"].to_list())), t], how="diagonal_relaxed")
                   .select(names).fill_null(0).sort("m", maintain_order=True))
        money = [c for c in t.columns if c != "m"]
        t = (t.with_columns(pl.sum_horizontal(money).alias("Net Due"))
              .join(bank, on="m", how="left", maintain_order="left")    # none before the ledger: a monthly file shows what is due
              .with_columns((pl.col("Net Due") - pl.col("Bank Paid (KP)")).round(0).alias("Difference")))
        pay_months = t
    return Report(
        portal="AJIO", raw=raw, raw_cols=RAW_COLS, value="SALE VALUE",
        settle="NET SETTLEMENT" if have_pay else None, money_cols=MONEY,
        reasons=[("Customer Return Reason", "Customer Return"), ("RTO Reason", "RTO")],
        pay_table=[("Invoice Value", "INVOICE VALUE"), ("Invoiced, Not Paid Yet", "INVOICE TO COME"), ("Invoices Paid", "INVOICE PAID"),
                   ("Credit Notes", "CREDIT NOTE DEBIT"), ("Net Settlement", "NET SETTLEMENT")],
        pay_months=pay_months, input_log=input_log, min_orders=200, recv_all=True)
