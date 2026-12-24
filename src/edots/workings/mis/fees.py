"""What each channel really paid in commission and shipping, for the MIS net figures: the fee check's own files
(AGENT WORK/<PORTAL>/FEE CHECK/FEES <PORTAL>.parquet, written with every business report) matched to OMSGuru's order lines.

A portal's bill and OMSGuru do not start from the same price (OMSGuru's Flipkart and Myntra values hold what the customer
pays the portal for delivery, its AJIO value is what AJIO pays, after its margin), so the rates are measured on OMSGuru's
value, order by order:

    commission %   commission of the matched orders / their OMSGuru value
    shipping Rs    per unit, everything else the portal kept (royalty and franchise fee too): OMSGuru value - paid out - commission

Taxes the portal holds back (TCS, TDS) are credits, not a cost. A channel with under MIN_ORDERS matched orders has no rate.
"""
from __future__ import annotations

import logging

import polars as pl

from ..core.config import output_dir

log = logging.getLogger("bindal.mis")

PORTALS = ("MYNTRA", "FLIPKART", "AJIO")
MIN_ORDERS = 50


def saved() -> pl.DataFrame | None:
    """Every portal's FEES file under one another; None when there is none. One that cannot be read is left out."""
    from ..core.drive import agent_folder
    from ..fee_check.report import FOLDER, fees_name
    frames = []
    for portal in PORTALS:
        try:
            folder = agent_folder(portal, FOLDER)
            path = folder.cached(fees_name(portal), output_dir("cache") / "fees") if folder else None
            if path:
                frames.append(pl.read_parquet(path))
        except Exception:  # noqa: BLE001 - the channel is then named as having no rate
            log.exception("%s: fees of the fee check not read", portal)
    return pl.concat(frames) if frames else None


def rates(lines: list[dict], channel_of, fees: pl.DataFrame | None) -> dict[str, dict]:
    """{channel: {commission (%), shipping (Rs per unit), orders, from, to}} from the order lines that are one line in
    OMSGuru and one in the portal's payment, of the same quantity. channel_of: a line's channel as the MIS names it."""
    if fees is None or not fees.height or not lines:
        return {}
    oms = pl.DataFrame([{"_i": i, "CHANNEL": channel_of(x), "KEY": [k for k in {x.get("order") or "", x.get("awb") or ""} if k],
                         "ORDER": x.get("order") or "", "VALUE": float(x.get("value") or 0), "UNITS": float(x["qty"])} for i, x in enumerate(lines)],
                       schema={"_i": pl.Int64, "CHANNEL": pl.Utf8, "KEY": pl.List(pl.Utf8), "ORDER": pl.Utf8, "VALUE": pl.Float64, "UNITS": pl.Float64})
    oms = oms.filter((pl.col("VALUE") > 0) & (pl.len().over("ORDER") == 1)).explode("KEY").drop_nulls("KEY")
    paid = fees.with_row_index("_p").explode("KEYS").drop_nulls("KEYS").unique(["_p", "KEYS"]).filter(pl.len().over("KEYS") == 1)
    got = oms.join(paid, left_on="KEY", right_on="KEYS").unique(["_i", "_p"])
    got = got.filter((pl.len().over("_i") == 1) & (pl.len().over("_p") == 1) & (pl.col("UNITS") == pl.col("QTY")))
    out = got.group_by("CHANNEL").agg(
        (pl.col("COMMISSION").sum() / pl.col("VALUE").sum() * 100).alias("commission"),
        ((pl.col("VALUE") - pl.col("PAYOUT") - pl.col("COMMISSION")).sum() / pl.col("UNITS").sum()).alias("shipping"),
        pl.len().alias("orders"), pl.col("ORDER DATE").min().alias("from"), pl.col("ORDER DATE").max().alias("to"))
    for r in out.sort("orders", descending=True).to_dicts():
        log.info("MIS rate of %s: commission %.2f %%, shipping and other fees Rs %.2f a unit, on %d paid orders of %s to %s", *r.values())
    return {r.pop("CHANNEL"): r for r in out.filter(pl.col("orders") >= MIN_ORDERS).to_dicts()}
