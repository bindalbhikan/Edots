"""Flipkart sale / return analysis (business reporting): the Myntra layout (workbook.py) from the
Seller Hub reports kept in PORTAL REPORTS.

  ORDER REPORT    "Orders" (Fulfilment Reports): one row per order item, status, dates - no price
  RETURN REPORT   "Returns": one row per return line (customer_return / courier_return)
  PAYMENT REPORT  "Settled Transactions" (Payment Reports): the settlement of every order item
                  (Sale Amount, marketplace fee, commission, refund, bank settlement value)

FINAL STATUS of an order item:
  Customer Return     a return line of type customer_return (a cancelled return = not returned)
  RTO                 a return line of type courier_return
  Cancelled           portal status CANCELLED / REJECTED
  Delivered           portal status DELIVERED, no return line
  (Return Type Pending: dropped 16 Nov 2026 - returns only from the Returns report, in the window) The old rule was:
                      taken from the order's own return reason when that reason is only ever one
                      type, otherwise it waits for the returns report (never guessed)
  In Transit          anything else (READY_TO_SHIP, APPROVED, ...)

  SALES REPORT    the tax "Sales Report" (or "Sales Report Archived" for older months): every sale,
                  return and cancellation event with its invoice value. Months before Feb 2026, whose
                  Orders report Flipkart no longer gives, come from it (SOURCE = Sales report: status
                  from the events, the return type from the Returns report when it has the item)

SALE VALUE = Price before discount of the sale in the tax Sales Report (owner's rule, 4 Nov 2026), else the
item's Sale Amount in Settled Transactions; NET SETTLEMENT = the sum of its Bank Settlement Values.
  MONTHLY REPORT  the owner's monthly file (sheet "Order Wise", Oct-25 to Apr-26): one row per order item
                  settled in that month, its Bank Settlement Value the same as Settled Transactions (checked
                  May-26 to Sep-26, item by item). It is the payment of months with no Settled Transactions
                  file, and the source of items no other report has (Nov-25, Dec-25: SOURCE = Monthly file).
                  Net Qty > 0 = delivered, else returned (checked against the Orders report, Mar-26 to
                  Aug-26). An item with no settlement (cancelled, most RTO) is not in it.

BRAND / design from MasterSheet (channel FLIPKART); CATEGORY = the article type Myntra lists the
same design under (else the SKU's category word).
"""
from __future__ import annotations

import logging
import re
from pathlib import Path

from typing import TYPE_CHECKING

from datetime import datetime

from .workbook import Report, add_months

if TYPE_CHECKING:
    import polars as pl

log = logging.getLogger("bindal.business_report")

CATEGORY_WORDS = {"COORD": "Co-Ords", "DRESS": "Dresses", "TOP": "Tops", "JUMPSUIT": "Jumpsuit", "SHIRT": "Shirts"}


from ..core.tables import pnum as _num  # noqa: E402 - one number reader (docs/CENTRALISE.md)

def _sheets(files: list[Path], sheet: str, header: int | None = 0) -> "pl.DataFrame":
    """The sheet of every file as one Polars text table (columns of all files, `_file` = the file's name)."""
    from ..core.tables import read_excel_text
    pl = _pl()
    frames = [read_excel_text(f, sheet, header=header).with_columns(_file=pl.lit(f.name)) for f in files]
    frames = [f for f in frames if f.height]
    return pl.concat(frames, how="diagonal_relaxed") if frames else pl.DataFrame()


RETURNED = ["RETURNED", "RETURN_REQUESTED"]          # the Orders report's own status of a piece that is coming or came back


def one_line_per_item(orders: "pl.DataFrame") -> "pl.DataFrame":
    """An item of several pieces has a line for each state its pieces are in (1 DELIVERED and 1 RETURNED, 4 CANCELLED and 1 RETURN_REQUESTED). Their
    quantities add up: all 5 such items of June to Oct 2026 have the sum as Quantity in their settlement (29 Dec 2026). One line for the item with all
    its pieces, `cancelled_quantity` the cancelled ones when others went on, `returned_quantity` the returned ones; the line with the return tells
    the rest, else the last one not cancelled. An item in several reports (`_file`) is as the last one has it."""
    pl = _pl()
    if not orders.height or not orders["order_item_id"].is_duplicated().any():
        return orders
    o = orders.with_row_index("_at")
    if "_file" in o.columns:
        o = o.filter(pl.col("_file") == pl.col("_file").last().over("order_item_id"))
    returned = pl.col("return_id").fill_null("").str.strip_chars() != "" if "return_id" in o.columns else pl.lit(False)
    state = pl.col("order_item_status").cast(pl.Utf8).str.to_uppercase()
    off = state.is_in(["CANCELLED", "REJECTED"]).fill_null(False)
    many = pl.len().over("order_item_id") > 1
    o = o.with_columns(returned.alias("_back"), off.alias("_off"))
    if "quantity" in o.columns:
        q = _num(pl.col("quantity")).fill_null(1).cast(pl.Float64)
        gone = q.filter(pl.col("_off")).sum().over("order_item_id")
        o = o.with_columns(pl.when(many).then(q.sum().over("order_item_id").round(0).cast(pl.Int64).cast(pl.Utf8)).otherwise(pl.col("quantity").cast(pl.Utf8)).alias("quantity"),
                           pl.when(many & (gone > 0) & ~pl.col("_off").all().over("order_item_id")).then(gone).alias("cancelled_quantity"),
                           pl.when(many).then(q.filter(state.is_in(RETURNED)).sum().over("order_item_id")).alias("returned_quantity"))
    return (o.sort(~pl.col("_off"), "_back", "_at").unique("order_item_id", keep="last", maintain_order=True)
             .sort("_at").drop("_at", "_back", "_off"))


def read_orders(files: list[Path]) -> "pl.DataFrame":
    o = _sheets(files, "Orders")
    return one_line_per_item(o) if o.height else o


def read_returns(files: list[Path]) -> "pl.DataFrame":
    return _sheets(files, "Returns")


def _col(name: str) -> str:
    return re.sub(r"\s+", " ", str(name).split("\n")[0]).strip()


def read_settled(files: list[Path]) -> "pl.DataFrame":
    """The "Orders" sheet of Settled Transactions files (header on the 2nd row, a sub-header row below)."""
    from ..core.tables import read_excel_text
    pl = _pl()
    frames = []
    for f in files:
        df = read_excel_text(f, "Orders", header=1)
        df = df.rename(dict(zip(df.columns, _unique([_col(c) for c in df.columns]))))
        df = df.filter(pl.col("Order item ID").is_not_null() & pl.col("NEFT ID").is_not_null())
        if df.height:
            frames.append(df.with_columns(_file=pl.lit(f.name)))
    return pl.concat(frames, how="diagonal_relaxed") if frames else pl.DataFrame()


def _unique(names: list[str]) -> list[str]:
    """Column names made unique (a repeated name: the later one ".1")."""
    seen: dict[str, int] = {}
    out = []
    for n in names:
        out.append(n if n not in seen else f"{n}.{seen[n]}")
        seen[n] = seen.get(n, 0) + 1
    return out


def read_sales(files: list[Path]) -> "pl.DataFrame":
    """The "Sales Report" sheet of tax Sales Report files (one row per sale / return / cancel event)."""
    return _sheets(files, "Sales Report")


def read_monthly(files: list[tuple[Path, datetime]]) -> "pl.DataFrame":
    """The "Order Wise" sheet of the owner's monthly files; one row per order item settled that month (Polars)."""
    from ..core.tables import pany_date, read_excel_text, unread_dates
    pl = _pl()
    frames = []
    for f, month in files:
        df = read_excel_text(f, "Order Wise")
        df = df.rename(dict(zip(df.columns, _unique([re.sub(r"\s+", " ", str(c)).strip().lower() for c in df.columns]))))
        df = df.rename({"bank settlement value": "payout", "order item id": "oi"}, strict=False)
        df = df.filter(pl.col("oi").str.contains(r"^(OI:)?\d+").fill_null(False))   # order lines only, no totals or non-order rows
        start = datetime(month.year, month.month, 1)
        nxt = add_months(start, 1)
        df = df.with_columns(oi=poi(pl.col("oi")), _day=pany_date(pl.col("order date")))
        unread_dates(df, "order date", "_day", f.name, log)
        df = df.with_columns(order_date=pl.when(pl.col("_day") < nxt).then(pl.col("_day").dt.strftime("%Y-%m-%d")),  # a mistyped later date: no date
                             _file=pl.lit(f.name), _month=pl.lit(start).cast(pl.Datetime("us"))).drop("_day")
        frames.append(df)
    return pl.concat(frames, how="diagonal_relaxed") if frames else pl.DataFrame()


def _rupees(text) -> float:
    """A transfer as the owner's monthly files list it: Rs 1.25 L, Rs 99.95 K."""
    m = re.search(r"([\d,.]+)\s*(K|L|Cr)?", str(text).replace("\u20b9", ""))
    return float(m[1].replace(",", "")) * {"K": 1e3, "L": 1e5, "Cr": 1e7, None: 1}[m[2]] if m else 0.0


def _float(v) -> float:
    """A cell as a number ("1,23,456.50" and "₹" read too); anything else NaN."""
    try:
        return float(re.sub(r"[₹,\s]", "", str(v))) if v is not None else float("nan")
    except ValueError:
        return float("nan")


def bank_paid(settled_files: list[tuple[Path, datetime]], monthly_files: list[tuple[Path, datetime]]) -> "pl.DataFrame | None":
    """Per payment month (`m`) what reached the bank: Settled Transactions' Net Bank Settlement, else the total row of the owner's
    monthly file (order money + non-order SPF + ads + storage), with the transfers that file lists (rounded by Flipkart)."""
    from ..core.tables import read_excel_text
    pl = _pl()
    rows = {}
    for f, month in settled_files:
        grid = [list(r) for r in read_excel_text(f, "Summary of report", header=None).rows()]
        grid = [r for r in grid if any(v is not None for v in r)]                       # empty rows and columns out
        keep = [j for j in range(len(grid[0]) if grid else 0) if any(r[j] is not None for r in grid)]
        grid = [[r[j] for j in keep] for r in grid]
        head = next((i for i, r in enumerate(grid) if str(r[0]).strip() == "Line Item"), None)
        if head is None or "Amount Settled (Rs.)" not in grid[head]:
            raise ValueError(f"{Path(f).name}: its 'Summary of report' sheet has no 'Line Item' row with an "
                             "'Amount Settled (Rs.)' column (Flipkart changed the layout?)")
        amount = grid[head].index("Amount Settled (Rs.)")
        net = [r for r in grid[head + 1:] if str(r[0]).startswith("Net Bank Settlement")]
        if net:
            rows[month] = {"Net Bank Paid": _float(net[0][amount]), "Transfers Listed": float("nan")}
    for f, month in monthly_files:
        if month in rows:
            continue
        d = read_excel_text(f, "Order Wise")
        d = d.rename({c: re.sub(r"\s+", " ", str(c)).strip().lower() for c in d.columns})
        d = d.rename({"bank settlement value": "payout"}, strict=False)
        kind = [str(v).strip().lower() for v in d["type"].to_list()]
        payout = d["payout"].to_list()
        total = [x for k, v in zip(kind, payout) if k in ("total", "grand total", "net total") and (x := _float(v)) == x]
        if not total:
            continue
        listed = float("nan")
        start = [i for i, k in enumerate(kind) if k == "payment"]
        if start:
            amounts = [str(v) for v in d["order item id"].to_list()[start[0] + 2:] if v is not None]
            listed = sum(_rupees(x) for x in amounts if "₹" in x or re.match(r"^[\d,.]+\s*(K|L)?$", x.strip())) or float("nan")
        rows[month] = {"Net Bank Paid": total[-1], "Transfers Listed": listed}
    if not rows:
        return None
    ms = sorted(rows)
    return pl.DataFrame({"m": ms, "Net Bank Paid": [rows[m]["Net Bank Paid"] for m in ms],
                         "Transfers Listed": [rows[m]["Transfers Listed"] for m in ms]},
                        schema={"m": pl.Datetime("us"), "Net Bank Paid": pl.Float64, "Transfers Listed": pl.Float64}
                        ).with_columns(pl.col("Net Bank Paid", "Transfers Listed").fill_nan(None))


def monthly_settled(monthly, have: set) -> "pl.DataFrame":
    """Rows in the shape of Settled Transactions, for the months in no Settled Transactions file (have).
    The file gives no payment date or NEFT id: the month is known, the id names the file. Polars."""
    pl = _pl()
    m = _frame(monthly)
    if not m.height:
        return pl.DataFrame()
    m = m.filter(~pl.col("_month").is_in([datetime(x.year, x.month, 1) for x in have]))
    if not m.height:
        return pl.DataFrame()
    money = (("Sale Amount (Rs.)", "sale amount"), ("Bank Settlement Value (Rs.)", "payout"), ("Marketplace Fee (Rs.)", "marketplace fee"),
             ("Commission (Rs.)", "commission"), ("Shipping Fee (Rs.)", "shipping fee"), ("Reverse Shipping Fee (Rs.)", "reverse shipping fee"),
             ("Refund (Rs.)", "refund"), ("Protection Fund (Rs.)", "claim"), ("TCS (Rs.)", "tcs"), ("TDS (Rs.)", "tds"))
    return m.select(pl.col("oi").alias("Order item ID"), pl.col("_month").dt.strftime("Monthly file %b-%y").alias("NEFT ID"),
                    pl.lit(None, dtype=pl.Utf8).alias("Payment Date"), "_month", "_file",
                    *[(pl.col(name) if name in m.columns else pl.lit(None, dtype=pl.Utf8)).alias(src) for src, name in money])


SETTLE_COLS = {"Sale Amount (Rs.)": "SALE AMOUNT", "Bank Settlement Value (Rs.)": "NET SETTLEMENT",
               "Marketplace Fee (Rs.)": "MARKETPLACE FEE", "Commission (Rs.)": "COMMISSION",
               "Shipping Fee (Rs.)": "SHIPPING FEE", "Reverse Shipping Fee (Rs.)": "REVERSE SHIPPING FEE",
               "Refund (Rs.)": "REFUND", "Protection Fund (Rs.)": "PROTECTION FUND", "TCS (Rs.)": "TCS", "TDS (Rs.)": "TDS"}


# ------------------------------------------------------------------ Polars (docs/libraries/06-polars.md)
def _pl():
    import polars as pl
    return pl


def poi(e: "pl.Expr") -> "pl.Expr":
    """An order item id as text, no "OI:" (oi() in Polars)."""
    pl = _pl()
    return e.cast(pl.Utf8).str.replace_all("OI:", "", literal=True).str.strip_chars()


def pclean(e: "pl.Expr") -> "pl.Expr":
    """clean() in Polars: no quotes, no "SKU:", outer spaces out."""
    pl = _pl()
    return e.cast(pl.Utf8).str.replace_all('"', "", literal=True).str.replace_all("SKU:", "", literal=True).str.strip_chars()


def pdt(e: "pl.Expr") -> "pl.Expr":
    """dt() in Polars: the first 19 characters of an ISO date / date-time (every Flipkart report date: YYYY-MM-DD,
    YYYY-MM-DD HH:MM:SS, with or without fractions); anything else -> null."""
    pl = _pl()
    s = e.cast(pl.Utf8).str.slice(0, 19)
    return pl.coalesce(s.str.to_datetime("%Y-%m-%d %H:%M:%S", strict=False),
                       s.str.to_datetime("%Y-%m-%dT%H:%M:%S", strict=False),
                       s.str.to_date("%Y-%m-%d", strict=False).cast(pl.Datetime("us")))


def _frame(df) -> "pl.DataFrame":
    pl = _pl()
    return pl.DataFrame() if df is None else df


def _get(df: "pl.DataFrame", name: str) -> "pl.Expr":
    """The column, or nulls when the file had none."""
    pl = _pl()
    return pl.col(name) if name in df.columns else pl.lit(None, dtype=pl.Utf8)


NO_ORDER_FIELDS = ["fsn", "product_title", "fulfilment_type", "return_reason", "return_sub_reason", "return_id",
                   "order_cancellation_date", "dispatched_date", "order_delivery_date", "dispatch_sla_breached",
                   "pickup_logistics_partner", "delivery_logistics_partner", "delivery_tracking_id"]


def monthly_items(monthly) -> "pl.DataFrame":
    """Per order item, in the shape of the Orders report: delivered when its Net Qty over all months is above 0."""
    pl = _pl()
    m = _frame(monthly)
    if not m.height:
        return pl.DataFrame()
    first = lambda c: pl.col(c).drop_nulls().first()  # noqa: E731 - pandas' groupby first: the first non-empty
    out = (m.with_columns(_net=_num(pl.col("net qty")).fill_null(0), _sold=_num(pl.col("sale qty")).fill_null(0))
            .sort("_month", maintain_order=True, nulls_last=True)
            .group_by("oi", maintain_order=True)
            .agg(order_id=first("order id"), order_date=first("order_date"), sku=first("sku"),
                 quantity=pl.col("_sold").max().clip(lower_bound=1), _n=pl.col("_net").sum()))
    return out.select(pl.col("oi").alias("order_item_id"), "order_id", "order_date", "sku", "quantity",
                      pl.when(pl.col("_n") > 0).then(pl.lit("DELIVERED")).otherwise(pl.lit("RETURNED")).alias("order_item_status"),
                      pl.lit("Monthly file").alias("_file"),
                      *[pl.lit(None, dtype=pl.Utf8).alias(c) for c in NO_ORDER_FIELDS])


def sales_items(sales) -> "pl.DataFrame":
    """Per order item from every month's tax Sales Report events merged (a month's file also holds
    earlier months' orders), by the order's own date: SKU, qty, Price before discount of the sale, and its
    status. Cancelled = as many Cancellation rows as Sale rows: an item with a Sale, a Cancellation and
    a second Sale was only invoiced again and stayed sold (3,422 of 9,331 such items were later returned).
    More Returns than Return Cancellations = returned; else delivered. Rows in the shape of the Orders
    report, for the months whose Orders report Flipkart no longer gives (before Feb 2026)."""
    pl = _pl()
    s = _frame(sales)
    if not s.height:
        return pl.DataFrame()
    s = (s.with_columns(_oi=poi(pl.col("Order Item ID")), _sub=pl.col("Event Sub Type").str.strip_chars(),
                        _val=_num(pl.col("Price before discount")))
          .unique(["_oi", "_sub", "Event Type", "_val", "Order Date", "Buyer Invoice ID"], keep="first", maintain_order=True))
    sale = s.filter(pl.col("_sub") == "Sale")
    first = (sale.sort("Order Date", maintain_order=True, nulls_last=True)
                 .unique("_oi", keep="first", maintain_order=True))
    n = lambda kind: (pl.col("_sub") == kind).sum()  # noqa: E731
    counts = s.group_by("_oi").agg(_sale=n("Sale"), _canc=n("Cancellation"), _ret=n("Return"), _retc=n("Return Cancellation"))
    value = sale.group_by("_oi").agg(_value=pl.col("_val").max())
    out = (first.join(counts, on="_oi", how="left", maintain_order="left")
                .join(value, on="_oi", how="left", maintain_order="left"))
    status = (pl.when((pl.col("_canc") > 0) & (pl.col("_canc") >= pl.col("_sale"))).then(pl.lit("CANCELLED"))
                .when(pl.col("_ret") > pl.col("_retc")).then(pl.lit("RETURNED")).otherwise(pl.lit("DELIVERED")))
    return out.select(pl.col("_oi").alias("order_item_id"), pl.col("Order ID").alias("order_id"),
                      pl.col("Order Date").alias("order_date"), pl.col("SKU").alias("sku"), pl.col("FSN").alias("fsn"),
                      pl.col("Product Title/Description").alias("product_title"),
                      pl.col("Item Quantity").alias("quantity"), pl.col("Fulfilment Type").alias("fulfilment_type"),
                      status.alias("order_item_status"), "_value", pl.lit("Sales Report").alias("_file"),
                      *[pl.lit(None, dtype=pl.Utf8).alias(c) for c in NO_ORDER_FIELDS
                        if c not in ("fsn", "product_title", "fulfilment_type")])


def settlement(st) -> "pl.DataFrame":
    """Per order item (`oi`): SALE VALUE (its largest Sale Amount), the sums of the money columns, the last
    payment date and NEFT id. SOLD: every Sale Amount added up, a sale paid again after its refund twice."""
    pl = _pl()
    s = _frame(st)
    if not s.height:
        return pl.DataFrame()
    s = (s.with_columns(oi=poi(pl.col("Order item ID")),
                        **{dst: _num(_get(s, src)).fill_null(0) for src, dst in SETTLE_COLS.items()},
                        _pay=pdt(pl.col("Payment Date")))
          .unique(["NEFT ID", "oi", "NET SETTLEMENT", "SALE AMOUNT", "_pay"], keep="first", maintain_order=True))
    return s.group_by("oi", maintain_order=True).agg(
        *[pl.col(c).sum() for c in SETTLE_COLS.values()], pl.col("SALE AMOUNT").sum().alias("SOLD"),
        pl.col("SALE AMOUNT").max().alias("SALE VALUE"), pl.col("_pay").max().alias("PAYMENT DATE"),
        pl.col("NEFT ID").drop_nulls().last().alias("NEFT ID"),
    ).with_columns(pl.when(pl.col("SALE VALUE") > 0).then(pl.col("SALE VALUE")).alias("SALE VALUE"))


def windowed_returns(returns, month_of_item: "pl.DataFrame", all_returns: bool = False) -> "pl.DataFrame":
    """The returns report lines (cancelled returns out) dated from their item's order month's 1st to the next month's
    14th (owner, 16 Nov 2026: a month's returns and RTO come from the returns report only, and only within that
    window). month_of_item: `oi` -> `_om` (order month); a line of an item with no order month is left out.
    A return in several files counts as the last of them has it: one still open in its month's file may be cancelled since.
    The lines keep their columns plus `oi` and `_d` (the return date). all_returns: no last day (myntra.raw_data_pl)."""
    pl = _pl()
    r = _frame(returns)
    if not r.height:
        return pl.DataFrame({"oi": [], "_d": []}, schema={"oi": pl.Utf8, "_d": pl.Datetime("us")})
    asked = pdt(pl.col("return_approval_date"))
    r = r.with_columns(oi=poi(pl.col("order_item_id")),
                       _d=pl.coalesce(asked, pdt(pl.col("return_requested_date"))) if "return_requested_date" in r.columns else asked)
    r = r.unique(["oi", "return_id"], keep="last", maintain_order=True) if "return_id" in r.columns else r
    r = r.filter(pl.col("return_status").fill_null("nan").str.to_lowercase() != "cancelled")   # the item stayed sold
    # a line with no return type (return id only "RI:", 26 in Apr-25..Oct-26) is no return: it sat at the same second as the
    # item's real RTO line and took its place now and then (17 Nov 2026)
    r = r.filter(pl.col("return_type").is_not_null()) if "return_type" in r.columns else r
    om = month_of_item.unique("oi", keep="last", maintain_order=True)
    return (r.join(om, on="oi", how="inner", maintain_order="left")
             .filter((pl.col("_d") >= pl.col("_om"))
                     & (pl.lit(all_returns) | (pl.col("_d") < pl.col("_om").dt.offset_by("1mo").dt.offset_by("14d"))))
             .drop("_om"))


SETTLE_OUT = ["SALE VALUE", "PAYMENT DATE", "NEFT ID"] + [c for c in SETTLE_COLS.values() if c != "SALE AMOUNT"]
RETURN_FIELDS = ["return_type", "return_id", "return_status", "return_result", "return_reason", "return_sub_reason", "_d", "return_completion_type",
                 "reverse_logistics_tracking_id", "return_completion_date"]


def raw_data(orders, returns, master, settled, category_of_design: dict[str, str] | None = None, sales=None,
             monthly=None, *, all_returns: bool = False) -> "pl.DataFrame":
    """One row per order item (Orders report, then items only the Sales Report or the owner's monthly files have),
    with its final status, return, settlement and master fields."""
    pl = _pl()
    o = _frame(orders).with_columns(oi=poi(pl.col("order_item_id")), _source=pl.lit("Orders report"))
    tax = sales_items(sales)
    parts = [o]
    if tax.height:
        parts.append(tax.filter(~pl.col("order_item_id").is_in(o["oi"].implode()))
                        .drop("_value").with_columns(oi=pl.col("order_item_id"), _source=pl.lit("Sales report")))
    items = monthly_items(monthly)
    if items.height:                                                   # items only the owner's monthly files have
        have = pl.concat([p.select("oi") for p in parts])["oi"].implode()
        parts.append(items.filter(~pl.col("order_item_id").is_in(have))
                          .with_columns(oi=pl.col("order_item_id"), _source=pl.lit("Monthly file")))
    o = pl.concat(parts, how="diagonal_relaxed")
    for c in NO_ORDER_FIELDS + ["order_item_status", "quantity", "cancelled_quantity", "returned_quantity", "order_id", "sku"]:
        if c not in o.columns:
            o = o.with_columns(pl.lit(None, dtype=pl.Utf8).alias(c))
    o = o.with_row_index("_row")

    month_of_item = o.select("oi", _om=pdt(pl.col("order_date")).dt.truncate("1mo"))
    r = windowed_returns(returns, month_of_item, all_returns)
    r = r.sort("_d", maintain_order=True, nulls_last=True).unique("oi", keep="last", maintain_order=True) if r.height else r
    r = r.select("oi", *[pl.col(c).alias(f"r.{c}") if c in r.columns else pl.lit(None, dtype=pl.Utf8).alias(f"r.{c}")
                         for c in RETURN_FIELDS], pl.lit(True).alias("r.hit"))

    m = _frame(master)
    fm = (m.filter(pl.col("Channel Name").str.to_uppercase() == "FLIPKART")
           .unique("Channel Listing SKU Code", keep="first", maintain_order=True)
           .select(pl.col("Channel Listing SKU Code").alias("_sku"),
                   *[pl.col(c).alias(f"m.{c}") for c in ["MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "Brand"]]))
    s = settlement(settled)
    s = (s.select("oi", *[pl.col(c).alias(f"s.{c}") for c in [*SETTLE_OUT, "SOLD"]]) if s.height else
         pl.DataFrame({"oi": []}, schema={"oi": pl.Utf8}).with_columns(*[pl.lit(None).alias(f"s.{c}") for c in [*SETTLE_OUT, "SOLD"]]))
    tv = (tax.select(pl.col("order_item_id").alias("oi"), pl.col("_value").alias("t.value")) if tax.height else
          pl.DataFrame({"oi": [], "t.value": []}, schema={"oi": pl.Utf8, "t.value": pl.Float64}))

    x = (o.with_columns(_sku=pclean(pl.col("sku")))
          .join(fm, on="_sku", how="left", maintain_order="left")
          .join(r, on="oi", how="left", maintain_order="left")
          .join(s, on="oi", how="left", maintain_order="left")
          .join(tv, on="oi", how="left", maintain_order="left"))
    day = lambda c: pdt(pl.col(c)).dt.truncate("1d")  # noqa: E731
    rtype, st = pl.col("r.return_type"), pl.col("order_item_status").cast(pl.Utf8).str.to_uppercase()
    # returned / RTO only by a returns report line in the window; the order report's own RETURNED status is not
    # kept up to date (owner), so an item it calls returned without such a line was delivered
    final = (pl.when(rtype == "customer_return").then(pl.lit("Customer Return"))
               .when(rtype == "courier_return").then(pl.lit("RTO"))
               .when(st.is_in(["CANCELLED", "REJECTED"])).then(pl.lit("Cancelled"))
               .when(st.is_in(["DELIVERED", "RETURNED", "RETURN_REQUESTED"])).then(pl.lit("Delivered"))
               .otherwise(pl.lit("In Transit")))
    x = x.with_columns(_final=final, _token=pl.col("_sku").str.split("-").list.get(1, null_on_oob=True)
                       .str.to_uppercase().replace_strict(CATEGORY_WORDS, default=None, return_dtype=pl.Utf8))
    ret = pl.col("_final").is_in(["Customer Return", "RTO"])
    cats = category_of_design or {}
    d = x.select(
        day("order_date").alias("ORDER DATE"),
        day("order_date").dt.truncate("1mo").alias("ORDER MONTH"),
        pl.col("order_id").alias("ORDER ID"), pl.col("oi").alias("ORDER ITEM ID"), pl.col("_sku").alias("SKU"),
        pl.col("fsn").alias("FSN"), pclean(pl.col("product_title")).alias("PRODUCT TITLE"),
        *[pl.col(f"m.{c}").alias(c) for c in ["MY SKU", "FINAL SKU", "FINAL MY SKU", "DESIGN-NO"]],
        pl.col("m.Brand").fill_null("Not Mapped").alias("BRAND"),
        pl.coalesce(pl.col("m.DESIGN-NO").replace_strict(cats, default=None, return_dtype=pl.Utf8) if cats else
                    pl.lit(None, dtype=pl.Utf8), pl.col("_token"),
                    pl.lit("Not Mapped")).alias("CATEGORY"),
        _num(pl.col("quantity")).fill_null(1).alias("QTY"),
        pl.col("fulfilment_type").alias("FULFILMENT TYPE"), pl.col("order_item_status").alias("PORTAL ORDER STATUS"),
        pl.col("_final").alias("FINAL STATUS"),
        pl.when(pl.col("r.hit")).then(pl.lit("Returns report")).otherwise(pl.lit("")).alias("RETURN TYPE SOURCE"),
        pl.when(ret).then(pl.coalesce(pl.col("r.return_reason"), pl.col("return_reason"))).otherwise(pl.lit("")).alias("REASON"),
        pl.when(ret).then(pl.coalesce(pl.col("r.return_sub_reason"), pl.col("return_sub_reason"))).otherwise(pl.lit("")).alias("SUB REASON"),
        pl.coalesce(pl.col("r.return_id"), pl.col("return_id")).alias("RETURN ID"),
        pl.col("r.return_status").alias("RETURN STATUS"), pl.col("r.return_result").alias("RETURN RESULT"),
        pl.col("r._d").dt.truncate("1d").alias("RETURN DATE"), pl.col("r._d").dt.truncate("1mo").alias("RETURN MONTH"),
        day("order_cancellation_date").alias("CANCELLED DATE"), day("dispatched_date").alias("DISPATCHED DATE"),
        day("order_delivery_date").alias("DELIVERED DATE"), pl.col("dispatch_sla_breached").alias("DISPATCH SLA BREACHED"),
        pl.coalesce(pl.col("pickup_logistics_partner"), pl.col("delivery_logistics_partner")).alias("COURIER"),
        # sale value: the tax Sales Report's Price before discount, else Settled Transactions' Sale Amount
        pl.coalesce(pl.col("t.value"), pl.col("s.SALE VALUE")).alias("SALE VALUE"),
        *[pl.col(f"s.{c}").alias(c) for c in SETTLE_OUT if c != "SALE VALUE"],
        pl.col("_source").alias("SOURCE"),
        pl.when(pl.col("s.NET SETTLEMENT").is_not_null()).then(pl.lit("Settled"))
          .when(pl.col("_final").is_in(["Delivered", "Customer Return"])).then(pl.lit("Payment Pending"))
          .otherwise(pl.lit("Not Applicable")).alias("PAYMENT STATUS"),
        # not in the workbook: the AWB it went out on, "Lost" on the way back, and the AWB it comes back on
        pl.col("delivery_tracking_id").cast(pl.Utf8).str.replace(r"^[^:]*:", "").str.to_uppercase().alias("FWD AWB"),      # "DTr:FMP..."
        pl.col("r.return_completion_type").alias("RETURN COMPLETION"), pl.col("r.reverse_logistics_tracking_id").alias("RETURN AWB"),
        # nor the day it was delivered back to us; the date of a return still on its way is only the promised one
        pl.when(pl.col("r.return_status").str.to_lowercase() == "completed").then(pl.coalesce(
            pl.col("r.return_completion_date").str.slice(0, 10).str.to_date("%d/%m/%Y", strict=False),
            pdt(pl.col("r.return_completion_date")).dt.date())).alias("RETURN BACK ON"),
        # nor this: the Sale Amount of the settlement alone, empty while Flipkart has only taken the money back (payment_recon)
        pl.col("s.SALE VALUE").alias("SETTLED SALE"),
        # nor this: the pieces of the item cancelled while others went on (one_line_per_item), for build_flipkart to split
        _num(pl.col("cancelled_quantity")).cast(pl.Float64).alias("CANCELLED PIECES"),
        # and the pieces its Orders report calls returned (returned_units)
        pl.when(pl.col("_source") == "Orders report").then(pl.coalesce(_num(pl.col("returned_quantity")).cast(pl.Float64),
                pl.when(st.is_in(RETURNED)).then(_num(pl.col("quantity")).cast(pl.Float64)))).alias("RETURNED PIECES"),
        # nor this: one piece whose sale Flipkart paid again after it took the money back, so that the sale is kept
        ((_num(pl.col("quantity")) == 1) & (pl.col("s.REFUND") < 0) & ((pl.col("s.SOLD") + 2 * pl.col("s.REFUND")).abs() <= 1))
        .fill_null(False).alias("PAID AGAIN"),
        # nor this: a sale taken back by a Sale Amount below 0 instead of a refund, and not paid again since (one paid again adds up to its sale)
        pl.when(pl.col("s.SOLD") < pl.col("s.SALE VALUE") / 2).then(pl.col("s.SOLD") - pl.col("s.SALE VALUE")).alias("SALE REVERSED"),
        "_row",
    ).sort(["ORDER DATE", "ORDER ITEM ID", "_row"], nulls_last=True).drop("_row")
    return d


def returned_units(raw: "pl.DataFrame", returns, all_returns: bool = False) -> "pl.Series":
    """Units returned per row of raw: the returns report quantity of the item's lines in its window (windowed_returns),
    each return once; a line can return no more than it holds. Only the returns report says that an item came back (owner, 16 Nov 2026). It
    writes quantity 1 for a parcel of 2 or 3 pieces the courier brought back, so of such an item the pieces the Orders report calls returned count
    when they are more: they are the pieces refunded, in all 26 items of June to Nov 2026 with a settlement (29 Dec 2026)."""
    pl = _pl()
    keys = raw.select(pl.col("ORDER ITEM ID").cast(pl.Utf8).alias("oi"), pl.col("ORDER MONTH").cast(pl.Datetime("us")).alias("_om"),
                      pl.col("QTY").cast(pl.Float64).alias("_q"),
                      (pl.col("RETURNED PIECES") if "RETURNED PIECES" in raw.columns else pl.lit(None)).cast(pl.Float64).alias("_own"))
    r = windowed_returns(returns, keys.select("oi", "_om"), all_returns)
    if not r.height:
        return pl.Series("units", [0.0] * raw.height, dtype=pl.Float64)
    units = (r.unique(["oi", "return_id"], keep="first", maintain_order=True)
              .group_by("oi").agg(_u=_num(pl.col("quantity")).fill_null(1).sum()))
    got = keys.join(units, on="oi", how="left", maintain_order="left")
    units = pl.when(pl.col("_u") > 0).then(pl.max_horizontal(pl.col("_u").cast(pl.Float64), "_own")).otherwise(0.0)
    return got.select(pl.min_horizontal(units, "_q").alias("units"))["units"]


RETURN_COLS = ["REASON", "SUB REASON", "RETURN ID", "RETURN STATUS", "RETURN RESULT", "RETURN DATE", "RETURN MONTH", "RETURN TYPE SOURCE"]
RAW_COLS = ["ORDER DATE", "ORDER MONTH", "ORDER ID", "ORDER ITEM ID", "SOURCE", "OMS STATUS", "SKU", "FSN", "PRODUCT TITLE", "MY SKU",
            "FINAL SKU", "FINAL MY SKU", "DESIGN-NO", "BRAND", "CATEGORY", "QTY", "SALE VALUE", "FULFILMENT TYPE",
            "PORTAL ORDER STATUS", "FINAL STATUS", "RETURN TYPE SOURCE", "REASON", "SUB REASON", "RETURN ID",
            "RETURN STATUS", "RETURN RESULT", "RETURN DATE", "RETURN MONTH", "CANCELLED DATE", "DISPATCHED DATE",
            "DELIVERED DATE", "DISPATCH SLA BREACHED", "COURIER", "PAYMENT DATE", "NEFT ID", "MARKETPLACE FEE",
            "COMMISSION", "SHIPPING FEE", "REVERSE SHIPPING FEE", "REFUND", "PROTECTION FUND", "TCS", "TDS",
            "NET SETTLEMENT", "PAYMENT STATUS"]
MONEY = {"SALE VALUE", "MARKETPLACE FEE", "COMMISSION", "SHIPPING FEE", "REVERSE SHIPPING FEE", "REFUND",
         "PROTECTION FUND", "TCS", "TDS", "NET SETTLEMENT"}
SPLIT_MONEY = MONEY | {"SETTLED SALE", "SALE REVERSED"}      # shared with them when an item is split by quantity
# but for these, all of the returned pieces, with the total that holds them. The claim Flipkart paid, shared, read as money received too much (29 Dec 2026)
OF_THE_RETURNED = {"REFUND": "NET SETTLEMENT", "PROTECTION FUND": "NET SETTLEMENT"}


def report(raw: "pl.DataFrame", settled, input_log: list, bank: "pl.DataFrame | None" = None) -> Report:
    from .workbook import present
    have_pay = bool(present(raw["NET SETTLEMENT"]).any())
    have_value = bool(present(raw["SALE VALUE"]).any())
    pay_months = None
    s = _frame(settled)
    if s.height:
        pl = _pl()
        month = pdt(pl.col("Payment Date")).dt.truncate("1mo")
        if "_month" in s.columns:                                    # a monthly file: its month
            month = pl.coalesce(month, pdt(pl.col("_month")))
        names = {"SALE AMOUNT": "Sale Amount", "MARKETPLACE FEE": "Marketplace Fee", "REFUND": "Refund", "TCS": "TCS",
                 "TDS": "TDS", "NET SETTLEMENT": "Order Settlement"}
        src_of = {dst: src for src, dst in SETTLE_COLS.items()}
        g = (s.with_columns(_m=month, **{n: _num(_get(s, src_of[c])).fill_null(0) for c, n in names.items()})
              .filter(pl.col("_m").is_not_null()).group_by("_m").agg(*[pl.col(n).sum() for n in names.values()]).sort("_m"))
        pay_months = g.select(pl.col("_m").cast(pl.Datetime("us")).alias("m"), *names.values())
        if bank is not None and bank.height:
            pay_months = (pay_months.join(bank, on="m", how="left", maintain_order="left")
                          .with_columns((pl.col("Net Bank Paid") - pl.col("Order Settlement")).alias("SPF, Ads, Storage"),
                                        (pl.col("Net Bank Paid") - pl.col("Transfers Listed")).round(0).alias("Difference")))
            pay_months = pay_months.select("m", *names.values(), "SPF, Ads, Storage", "Net Bank Paid", "Transfers Listed", "Difference")
    return Report(
        portal="FLIPKART", raw=raw, raw_cols=RAW_COLS,
        value="SALE VALUE" if have_value else None, settle="NET SETTLEMENT" if have_pay else None, money_cols=MONEY,
        reasons=[("Customer Return Reason", "Customer Return"), ("RTO Reason", "RTO")],
        pay_table=[("Marketplace Fee", "MARKETPLACE FEE"), ("Commission", "COMMISSION"), ("Refund", "REFUND"),
                   ("TCS", "TCS"), ("TDS", "TDS"), ("Net Settlement", "NET SETTLEMENT")],
        pay_months=pay_months, input_log=input_log, min_orders=300, recv_all=True)
