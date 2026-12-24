"""The fee check's rules: what a portal charged on every paid sale line against the rate its calculator had on the order's
day (the calculators' rate history: cards.py). Pure tables in, tables out.

Amounts hold the 18 % GST on fees, as the portal takes them. A line is
  Charged more      commission and fixed fee together are more than TOLERANCE over the saved rates
  As agreed         together at the saved rates, or less (incentives and TP events lower Myntra's fees)
  Rate not saved    no saved rate for that day, brand and category: counted and named. Flagged only when Flipkart's bill
                    is above the rate the bill itself states

Checked on the real October and November 2026 payment files:
  Myntra    commission = rate x customer_paid_amt, GST in it. The slab is the one of the order report's seller price. The
            Commission column also holds `commission_discount` (an extra amount per order) and, on lines whose TCS columns
            are 0, the TCS (0.5 % of the price without 5 % GST). Fixed fee without GST; a line paid in parts is summed first.
            In its sales Myntra takes a higher commission with a much lower fixed fee, so the two are never judged apart.
  Flipkart  commission = Commission Rate (%) x (Sale Amount + Total Offer Amount + My share). A rate can change within a
            day, so the highest rate of the day before, the day and the day after counts.
  AJIO      buys at the Invoice Value; its margin is in no calculator, so it is shown and not judged.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import timedelta

import polars as pl

from ..core.tables import pnum

GST = 1.18
TOLERANCE = 1.0
TCS = 0.005 / 1.05
MORE, OK, UNKNOWN = "Charged more", "As agreed", "Rate not saved"
F = pl.Float64
LINE_COLS = {"ACCOUNT": pl.Utf8, "ORDER DATE": pl.Date, "ORDER ID": pl.Utf8, "LINE ID": pl.Utf8, "SKU": pl.Utf8, "BRAND": pl.Utf8,
             "CATEGORY": pl.Utf8, "PRICE": F, "SALE VALUE": F, "COMMISSION": F, "AGREED COMMISSION": F, "FIXED FEE": F,
             "AGREED FIXED FEE": F, "OTHER FEES": F, "CHARGED MORE": F, "RESULT": pl.Utf8, "WHY": pl.Utf8, "RETURNED": pl.Boolean,
             "QTY": F, "PAYOUT": F, "KEYS": pl.List(pl.Utf8)}
EXTRA_COLS = {"FEE": pl.Utf8, "ACCOUNT": pl.Utf8, "ORDER MONTH": pl.Date, "ORDERS": pl.Int64, "AMOUNT": F, "FROM": pl.Date, "TO": pl.Date}


KNOWN = pl.col("AGREED COMMISSION").is_not_null() & pl.col("AGREED FIXED FEE").is_not_null()     # both rates were saved for the line


@dataclass
class Check:
    portal: str
    lines: pl.DataFrame                    # LINE_COLS, one row per paid sale line
    extras: pl.DataFrame                   # EXTRA_COLS: what was charged, and kept, that no calculator has a rate for
    judged: bool = True                    # False: the portal's rate is in no calculator (AJIO)


def _text(df: pl.DataFrame, name: str) -> pl.Expr:
    return (pl.col(name) if name in df.columns else pl.lit(None)).cast(pl.Utf8).str.strip_chars()


def _num(df: pl.DataFrame, name: str) -> pl.Expr:
    """The column's number, 0 where the file has none."""
    return (pnum(pl.col(name)) if name in df.columns else pl.lit(None, dtype=F)).fill_null(0.0)


def _id(df: pl.DataFrame, name: str) -> pl.Expr:
    t = _text(df, name).str.replace(r"\.0$", "").str.strip_chars("'")
    return pl.when(t != "").then(t)


def low(e: pl.Expr) -> pl.Expr:
    return e.cast(pl.Utf8).str.strip_chars().str.to_lowercase()


def agreed(lines: pl.DataFrame, card: pl.DataFrame, on: list[str], prices: list[str], value: str, days: int = 0) -> pl.Series:
    """For each line the highest saved `value` of its keys and price slab (LO <= one of `prices` <= HI), read on its ORDER DATE;
    null when that day was not read. days: the rates of so many days before and after count too."""
    if not card.height or not lines.height:
        return pl.Series(value, [None] * lines.height, dtype=F)
    x = lines.with_row_index("_r").select("_r", "ORDER DATE", *prices, *on).join(card.select(*on, "LO", "HI", "FROM", "TILL", value), on=on)
    slab = pl.any_horizontal(*((pl.col(p) >= pl.col("LO")) & (pl.col(p) <= pl.col("HI")) for p in prices))
    day, near = pl.col("ORDER DATE"), timedelta(days=days)
    x = x.filter(slab & (day + near >= pl.col("FROM")) & (day - near <= pl.col("TILL")))
    known = x.filter((day >= pl.col("FROM")) & (day <= pl.col("TILL"))).select("_r").unique()
    best = x.join(known, on="_r", how="semi").group_by("_r").agg(pl.col(value).max())
    return lines.with_row_index("_r").select("_r").join(best, on="_r", how="left", maintain_order="left")[value]


def _judge(x: pl.DataFrame) -> pl.DataFrame:
    """RESULT, WHY and CHARGED MORE from the charged and agreed columns; `_BILL` (when there): what the portal's own bill
    comes to at the rate it states."""
    bill = pl.col("_BILL") if "_BILL" in x.columns else pl.lit(None, dtype=F)
    com = pl.col("COMMISSION") - pl.when(KNOWN).then(pl.min_horizontal("AGREED COMMISSION", bill)).otherwise(bill)
    fee = pl.when(KNOWN).then(pl.col("FIXED FEE") - pl.col("AGREED FIXED FEE")).otherwise(0.0)
    over = (com + fee).round(2)
    more = (over > TOLERANCE).fill_null(False)
    # over by more than TOLERANCE together means that at least one of the two is over by more than half of it
    why = pl.concat_str(pl.when(com > TOLERANCE / 2).then(pl.lit("Commission")), pl.when(fee > TOLERANCE / 2).then(pl.lit("Fixed fee")),
                        separator=" + ", ignore_nulls=True)
    return x.with_columns(
        pl.when(more).then(over).alias("CHARGED MORE"), pl.when(more).then(why).alias("WHY"),
        pl.when(more).then(pl.lit(MORE)).when(KNOWN).then(pl.lit(OK)).otherwise(pl.lit(UNKNOWN)).alias("RESULT"),
    ).select(pl.col(c).cast(t) for c, t in LINE_COLS.items()).sort("ORDER DATE", "LINE ID", nulls_last=True)


def _extras(x: pl.DataFrame, fees: dict[str, str]) -> pl.DataFrame:
    """One row per fee (column -> its name), account and order month that was charged. Only orders not returned: a return
    gives these fees back with the commission (checked on both portals' October and November 2026 files)."""
    out = [pl.DataFrame(schema=EXTRA_COLS)]
    for col, name in fees.items():
        got = x.filter((pl.col(col).abs() > 0.005) & ~pl.col("RETURNED"))
        out.append(got.group_by("ACCOUNT", pl.col("ORDER DATE").dt.truncate("1mo").alias("ORDER MONTH")).agg(
            pl.col("ORDER ID").n_unique().cast(pl.Int64).alias("ORDERS"), pl.col(col).sum().round(2).alias("AMOUNT"),
            pl.col("ORDER DATE").min().alias("FROM"), pl.col("ORDER DATE").max().alias("TO"),
        ).with_columns(pl.lit(name).alias("FEE")).select(pl.col(c).cast(t) for c, t in EXTRA_COLS.items()))
    return pl.concat(out).sort("FEE", "ACCOUNT", "ORDER MONTH")


MYNTRA_EXTRAS = {"_FLAT": "Extra amount per order (commission_discount)", "_ROYALTY": "Royalty / other forward charges",
                 "_CUT": "Seller price less the price Myntra settles on"}


def myntra(orders: pl.DataFrame, pay: pl.DataFrame, commission: pl.DataFrame, fixed: pl.DataFrame) -> Check:
    """orders: the Orders reports (text, ACCOUNT); pay: business_report.myntra.payments_pl of the payment reports;
    commission / fixed: cards.myntra."""
    fwd = pay.filter(pl.col("Order_Type") == "Forward")
    tcs = _num(pay, "IGST_TCS") + _num(pay, "CGST_TCS") + _num(pay, "SGST_TCS")
    base = _num(pay, "customer_paid_amt")
    flat = _num(pay, "commission_discount")
    paid = fwd.with_columns(_BASE=base, _FLAT=flat, _COM=_num(pay, "Commission") - flat - pl.when(tcs.abs() < 0.005).then(base * TCS).otherwise(0.0),
                            _FIX=_num(pay, "fixed_fee"), _LOG=_num(pay, "Logistics_Commission"), _ROYALTY=_num(pay, "fwdAdditionalCharges")) \
              .group_by("order_line_id").agg(pl.col("_BASE", "_FLAT", "_COM", "_FIX", "_LOG", "_ROYALTY").sum()).filter(pl.col("_BASE") > 0)
    back = pay.filter(pl.col("Order_Type") == "Reverse").select("order_line_id").unique().with_columns(_BACK=pl.lit(True))
    o = orders.select(
        _text(orders, "ACCOUNT").alias("ACCOUNT"), _text(orders, "created on").str.slice(0, 10).str.to_date("%Y-%m-%d", strict=False).alias("ORDER DATE"),
        _id(orders, "store order id").alias("ORDER ID"), _id(orders, "order line id").alias("LINE ID"), _text(orders, "seller sku code").alias("SKU"),
        _text(orders, "brand").alias("BRAND"), _text(orders, "article type").alias("CATEGORY"),
        _num(orders, "seller price").alias("PRICE"), _num(orders, "final amount").alias("SALE VALUE"),
        pl.concat_list(_id(orders, c) for c in ("seller order id", "order release id", "store order id", "order tracking number")).list.drop_nulls().alias("KEYS"),
    ).unique("LINE ID", keep="last", maintain_order=True)
    x = o.join(paid, left_on="LINE ID", right_on="order_line_id", how="inner").join(back, left_on="LINE ID", right_on="order_line_id", how="left")
    x = x.with_columns(_b=low(pl.col("BRAND")), _c=low(pl.col("CATEGORY")))
    on = ["ACCOUNT", "_b", "_c"]
    part = lambda t: t.with_columns(_b=low(pl.col("BRAND")), _c=low(pl.col("CATEGORY")))  # noqa: E731
    rate, fee = agreed(x, part(commission), on, ["PRICE"], "RATE"), agreed(x, part(fixed), on, ["PRICE"], "FEE")
    x = x.with_columns(
        (pl.col("_BASE") * rate / 100).round(2).alias("AGREED COMMISSION"), (fee * GST).round(2).alias("AGREED FIXED FEE"),
        pl.col("_COM").round(2).alias("COMMISSION"), (pl.col("_FIX") * GST).round(2).alias("FIXED FEE"),
        # pick and pack (Myntra's own warehouse) and every charge no calculator has
        (pl.col("_LOG") - pl.col("_FIX") * GST + pl.col("_FLAT") + pl.col("_ROYALTY")).round(2).alias("OTHER FEES"),
        pl.lit(1.0).alias("QTY"), pl.col("_BACK").fill_null(False).alias("RETURNED"),
        (pl.col("_BASE") - pl.col("_COM") - pl.col("_FLAT") - pl.col("_LOG") - pl.col("_ROYALTY")).round(2).alias("PAYOUT"),
        # a line only partly paid so far is no price cut
        pl.when((pl.col("PRICE") - pl.col("_BASE")).is_between(0.5, 20)).then(pl.col("PRICE") - pl.col("_BASE")).otherwise(0.0).alias("_CUT"))
    return Check("MYNTRA", _judge(x), _extras(x, MYNTRA_EXTRAS))


FLIPKART_EXTRAS = ["Franchise Fee (Rs.)", "Shipping Fee (Rs.)", "Reverse Shipping Fee (Rs.)", "Collection Fee (Rs.)", "Shopsy Marketing Fee (Rs.)",
                   "Product Cancellation Fee (Rs.)", "Installation Fee (Rs.)", "Tech Visit Fee (Rs.)",
                   "Uninstallation & Packaging Fee (Rs.)"]


def flipkart(settled: pl.DataFrame, brands: pl.DataFrame, card: pl.DataFrame) -> Check:
    """settled: business_report.flipkart.read_settled; brands: SKU -> BRAND as on the portal; card: cards.flipkart."""
    n = lambda c: _num(settled, c)  # noqa: E731
    day = _text(settled, "Order Date").str.slice(0, 10).str.to_date("%Y-%m-%d", strict=False)
    returned = settled.filter(n("Refund (Rs.)") != 0).select(_id(settled, "Order item ID").alias("LINE ID")).unique().with_columns(_BACK=pl.lit(True))
    x = settled.filter((n("Sale Amount (Rs.)") > 0) & (n("Refund (Rs.)") == 0)).select(
        pl.lit("").alias("ACCOUNT"), day.alias("ORDER DATE"), _id(settled, "Order ID").alias("ORDER ID"),
        _id(settled, "Order item ID").alias("LINE ID"), _text(settled, "Seller SKU").alias("SKU"), _text(settled, "Product Sub Category").alias("CATEGORY"),
        (n("Sale Amount (Rs.)") + n("Total Offer Amount (Rs.)") + n("My share (Rs.)")).alias("SALE VALUE"), n("Commission Rate (%)").alias("_RATE"),
        (-n("Commission (Rs.)") * GST).round(2).alias("COMMISSION"), (-n("Fixed Fee (Rs.)") * GST).round(2).alias("FIXED FEE"),
        (-n("Marketplace Fee (Rs.)") * GST).round(2).alias("_ALL"), n("Quantity").replace(0.0, 1.0).alias("QTY"),
        pl.when(_text(settled, "Fulfilment Type").str.to_lowercase().str.contains("flipkart")).then(pl.lit("FBF")).otherwise(pl.lit("NON_FBF")).alias("_f"),
        *((-n(c) * GST).round(2).alias(c) for c in FLIPKART_EXTRAS))
    x = x.with_columns(_s=pl.col("SKU").str.to_uppercase()).join(brands.select(pl.col("SKU").str.to_uppercase().alias("_s"), "BRAND").unique("_s"), on="_s", how="left")
    x = x.join(returned, on="LINE ID", how="left").with_columns(_b=low(pl.col("BRAND")), _c=low(pl.col("CATEGORY")), PRICE=pl.col("SALE VALUE") / pl.col("QTY"))
    c = card.with_columns(_b=low(pl.col("BRAND")), _c=low(pl.col("CATEGORY")), _f=pl.col("FULFILMENT"))
    on = ["_b", "_c", "_f"]
    rate, fee = agreed(x, c, on, ["PRICE"], "RATE", days=1), agreed(x, c, on, ["PRICE"], "FEE", days=1)
    x = x.with_columns(
        (pl.col("SALE VALUE") * rate / 100 * GST).round(2).alias("AGREED COMMISSION"), (fee * GST * pl.col("QTY")).round(2).alias("AGREED FIXED FEE"),
        (pl.col("SALE VALUE") * pl.col("_RATE") / 100 * GST).round(2).alias("_BILL"), pl.col("_BACK").fill_null(False).alias("RETURNED"),
        (pl.col("_ALL") - pl.col("COMMISSION") - pl.col("FIXED FEE")).round(2).alias("OTHER FEES"), (pl.col("SALE VALUE") - pl.col("_ALL")).round(2).alias("PAYOUT"),
        pl.concat_list("ORDER ID").alias("KEYS"))
    return Check("FLIPKART", _judge(x), _extras(x, {c: c.removesuffix(" (Rs.)").capitalize() for c in FLIPKART_EXTRAS}))


def ajio(raw: pl.DataFrame) -> Check:
    """The business report's RAW DATA: what AJIO keeps of its selling price (SALE VALUE less INVOICE VALUE). Not judged."""
    x = raw.filter((pl.col("SALE VALUE") > 0) & (pl.col("INVOICE VALUE") > 0) & (pl.col("FINAL STATUS") != "Cancelled").fill_null(True))
    x = x.select(pl.lit("").alias("ACCOUNT"), pl.col("ORDER DATE").cast(pl.Date), _id(raw, "CUST ORDER NO").alias("ORDER ID"),
                 _id(raw, "SELLER ORDER NO").alias("LINE ID"), _text(raw, "SELLER SKU").alias("SKU"), _text(raw, "BRAND").alias("BRAND"),
                 _text(raw, "CATEGORY").alias("CATEGORY"), pl.col("SELLING PRICE").cast(F).alias("PRICE"), pl.col("SALE VALUE").cast(F),
                 (pl.col("SALE VALUE") - pl.col("INVOICE VALUE")).cast(F).round(2).alias("COMMISSION"), pl.lit(None, F).alias("AGREED COMMISSION"),
                 pl.lit(0.0).alias("FIXED FEE"), pl.lit(None, F).alias("AGREED FIXED FEE"), pl.lit(0.0).alias("OTHER FEES"),
                 pl.col("FINAL STATUS").is_in(["Customer Return", "RTO"]).fill_null(False).alias("RETURNED"), pl.col("QTY").cast(F),
                 pl.col("INVOICE VALUE").cast(F).alias("PAYOUT"),
                 pl.concat_list(_id(raw, "SELLER ORDER NO"), _id(raw, "CUST ORDER NO")).list.drop_nulls().alias("KEYS"))
    return Check("AJIO", _judge(x), pl.DataFrame(schema=EXTRA_COLS), judged=False)


def summary(c: Check) -> pl.DataFrame:
    """One row per order month and account (AJIO: brand), newest last. A figure of no line is empty, never 0."""
    who = "ACCOUNT" if c.judged else "BRAND"
    x = c.lines.with_columns(pl.col("ORDER DATE").dt.strftime("%Y-%m").alias("ORDER MONTH"))
    kept = ~pl.col("RETURNED")
    more = pl.col("RESULT") == MORE
    fees = pl.col("FIXED FEE") + pl.col("OTHER FEES")
    cols = [pl.len().alias("ORDERS PAID"), pl.col("SALE VALUE").sum().round(2), pl.col("COMMISSION").sum().round(2),
            (pl.col("COMMISSION").sum() / pl.col("SALE VALUE").sum() * 100).round(2).alias("COMMISSION %")]
    if c.judged:
        cols = [pl.len().alias("ORDERS PAID"), KNOWN.sum().alias("CHECKED"), (~KNOWN).sum().alias("RATE NOT SAVED"), more.sum().alias("CHARGED MORE"),
                pl.col("CHARGED MORE").filter(more & kept).sum().round(2).alias("CHARGED MORE RS (NOT RETURNED)"), *cols[1:],
                fees.sum().round(2).alias("FIXED AND OTHER FEES"), fees.mean().round(2).alias("FIXED AND OTHER PER ORDER")]
    return x.group_by("ORDER MONTH", who).agg(cols).sort("ORDER MONTH", who)


def charged_more(c: Check) -> pl.DataFrame:
    """The lines charged more than the saved rate, the largest first; a returned one had its commission given back."""
    return c.lines.filter(pl.col("RESULT") == MORE).sort("CHARGED MORE", descending=True).select(
        "ORDER DATE", "ACCOUNT", "ORDER ID", "LINE ID", "SKU", "BRAND", "CATEGORY", "PRICE", "SALE VALUE", "COMMISSION", "AGREED COMMISSION",
        "FIXED FEE", "AGREED FIXED FEE", "CHARGED MORE", "WHY", pl.when("RETURNED").then(pl.lit("Yes")).otherwise(pl.lit("No")).alias("RETURNED"))


def charged(c: Check) -> pl.DataFrame:
    """What the MIS needs of every paid line (mis/fees.py): its order ids, what it paid out and the commission in it."""
    com = pl.lit(0.0) if not c.judged else pl.col("COMMISSION")          # AJIO's margin is out of the order value already
    return c.lines.select(pl.lit(c.portal).alias("PORTAL"), "KEYS", "ORDER DATE", "QTY", "PAYOUT", com.alias("COMMISSION"))
