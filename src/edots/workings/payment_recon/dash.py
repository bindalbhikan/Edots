"""What the dashboard's Payments page shows of one portal's payment reconciliation: the money to claim, the payouts missing
from the payment reports, the months and the orders. An amount that is not known is null, never 0."""
from __future__ import annotations

from datetime import date

import polars as pl

from . import recon

KEYS = {"MYNTRA": "recon_myntra", "FLIPKART": "recon_flipkart", "AJIO": "recon_ajio"}
ORDERS = 300                       # the largest claims on the page; the claim file has every one


def _total(x: pl.DataFrame, amount: str) -> dict:
    """count, how many of them have a known amount, and the sum of those (null when none is known)."""
    known = x[amount].drop_nulls()
    return {"count": x.height, "valued": len(known), "amount": round(float(known.sum()), 2) if len(known) or not x.height else None}


def summary(rec: recon.Recon, today: date) -> dict:
    # nothing is short on a return whose item never came: what is lost is the sale money taken back
    p = rec.problems.with_columns(pl.when(pl.col("PROBLEM") == recon.LOST).then(-pl.col("TAKEN BACK")).otherwise(pl.col("DIFFERENCE").abs()).alias("_GAP"))
    claims, late, missing = rec.claims, rec.too_late, p.filter(pl.col("PROBLEM") == recon.PAYOUT_MISSING)
    ask = p.filter(pl.col("WHAT TO DO").is_in(recon.CLAIM) & pl.col("CLAIM WINDOW").ne_missing(recon.OVER))
    unknown = ask.filter(pl.col("CLAIM AMOUNT").is_null()).height
    days = (missing.group_by("ACCOUNT", "DELIVERED DATE").agg(pl.len().alias("count"), pl.col("_GAP").sum().round(2).alias("amount"))
                   .sort("DELIVERED DATE", "ACCOUNT", nulls_last=True))
    # the day the portal paid the other orders of that account and delivery day: the payout to look for in the portal
    others = rec.lines.filter((pl.col("STATUS") == recon.DELIVERED) & pl.col("PAY DATE").is_not_null() & pl.col("DELIVERED DATE").is_not_null())
    others = others.group_by("ACCOUNT", "DELIVERED DATE").agg(pl.col("PAY DATE").mode().sort().first().alias("paid"))
    days = days.join(others, on=["ACCOUNT", "DELIVERED DATE"], how="left", nulls_equal=True, maintain_order="left")
    told = p.with_columns(recon.to_do())
    kinds = told.group_by("PROBLEM", "WHAT TO DO").agg(pl.len().alias("n")).sort(["n", "PROBLEM", "WHAT TO DO"], descending=[True, False, False])
    months = recon.summary(rec).filter(pl.col("ORDER MONTH") != "TOTAL")
    months = months.with_columns(pl.col("ORDER MONTH").str.slice(0, 7))
    total = _total(claims, "CLAIM AMOUNT")
    return {
        "portal": rec.portal, "date": today, "paid_to": rec.paid_to,
        "claim": {"count": total["count"] + unknown, "valued": total["valued"],
                  "amount": total["amount"] if total["count"] or not unknown else None, "estimated": int(claims["ESTIMATED"].sum() or 0)},
        # only a portal with a claim window (Myntra, Flipkart): its days, what is past them, what has no known last date or amount
        "window": recon.claim_days(rec.portal), "late": _total(late, "CLAIM AMOUNT"),
        "undated": _total(ask.filter((pl.col("CLAIM WINDOW") == recon.NOT_KNOWN_DAY) | pl.col("CLAIM AMOUNT").is_null()), "CLAIM AMOUNT"),
        "missing": {**_total(missing, "_GAP"),
                    "days": [{"account": a or "", "day": d, "count": n, "amount": v, "paid": q} for a, d, n, v, q in days.iter_rows()]},
        "problems": [{"name": k, "todo": t, **_total(told.filter(pl.col("PROBLEM") == k, pl.col("WHAT TO DO") == t), "_GAP")} for k, t, _ in kinds.iter_rows()],
        "months": [{"month": m["ORDER MONTH"], "should": m["SHOULD GET"], "received": m["RECEIVED"], "claim": m["TO CLAIM"], "late": m["TOO LATE TO CLAIM"],
                    "missing": m["PAYOUT MISSING"], "not_due": m["NOT DUE YET"], "orders": m["ORDERS"]} for m in months.to_dicts()],
        "orders": [{"account": r.get("ACCOUNT") or "", "order": r["ORDER ID"], "sku": r["SKU"], "date": r["ORDER DATE"],
                    "problem": r["PROBLEM"], "amount": r["CLAIM AMOUNT"], "estimated": r["ESTIMATED"] == "Yes", "last": r.get("LAST DATE")}
                   for r in recon.claim_list(rec).head(ORDERS).to_dicts()],
        "left_out": rec.left_out, "left_out_months": recon.month_text(rec.left_out_months),
    }
