"""What the dashboard's Payments page shows of one portal's fee check. A figure that is not known is null, never 0."""
from __future__ import annotations

from datetime import date

import polars as pl

from . import rules

KEYS = {"MYNTRA": "fee_myntra", "FLIPKART": "fee_flipkart", "AJIO": "fee_ajio"}
ORDERS = 100                       # the largest on the page; the file has every one


def summary(c: rules.Check, today: date) -> dict:
    x = c.lines
    more = x.filter(pl.col("RESULT") == rules.MORE)
    kept = more.filter(~pl.col("RETURNED"))          # a returned order's commission was given back
    checked = x.filter(rules.KNOWN).height
    fees = pl.col("FIXED FEE") + pl.col("OTHER FEES")
    months = x.group_by(pl.col("ORDER DATE").dt.strftime("%Y-%m").alias("month")).agg(
        pl.len().alias("orders"), rules.KNOWN.sum().alias("checked"), ((pl.col("RESULT") == rules.MORE) & ~pl.col("RETURNED")).sum().alias("over"),
        (pl.col("COMMISSION").sum() / pl.col("SALE VALUE").sum() * 100).round(2).alias("commission_pct"), fees.mean().round(2).alias("fees_order"),
    ).sort("month")
    extras = c.extras.group_by("FEE").agg(pl.col("ORDERS").sum(), pl.col("AMOUNT").sum().round(2), pl.col("FROM").min(), pl.col("TO").max()).sort("AMOUNT", descending=True)
    return {
        "portal": c.portal, "date": today, "judged": c.judged,
        "from": x["ORDER DATE"].min(), "to": x["ORDER DATE"].max(), "orders": x.height,
        "checked": checked if c.judged else 0, "no_rate": x.height - checked if c.judged else 0,
        "over": {"count": kept.height, "amount": round(float(kept["CHARGED MORE"].sum() or 0), 2)},
        "months": months.to_dicts(),
        "extras": [{"name": n, "orders": o, "amount": a, "from": f, "to": t} for n, o, a, f, t in extras.iter_rows()],
        "list": [{"account": r["ACCOUNT"], "order": r["ORDER ID"], "sku": r["SKU"], "date": r["ORDER DATE"], "why": r["WHY"], "amount": r["CHARGED MORE"]}
                 for r in kept.sort("CHARGED MORE", descending=True).head(ORDERS).to_dicts()],
    }
