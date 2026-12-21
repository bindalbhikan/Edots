"""The simple P&L of a portal (owner, 12 Dec 2026: "simple, sheet monthly yearly data ke sath"), made with every
business report from the same order lines, so its sale and payment figures are the report's own.

    AGENT WORK/BUSINESS REPORTING/<PORTAL> P&L <FIRST MON-YY> TO <LAST MON-YY>.xlsx   (the older one to the trash)

Sheets:
* P&L: one row per order month, a total per financial year (April to March). Columns:
  GROSS SALE (the value of every line), LESS RETURNS (cancelled + RTO + customer return + in transit: gross less net),
  NET SALE (Delivered), LESS PORTAL CHARGES (net received less net sale: commission, fees, shipping, return charges),
  NET RECEIVED (the report's Net Received), LESS PRODUCT COST (FINAL COST x delivered units), GROSS PROFIT, GROSS PROFIT %.
* SKU WISE: the latest financial year by style (FINAL MY SKU), only months whose sale and payment are known.
* NOTES: what is "-" and why, the cost source, the styles without a cost.

A figure that is not known is "-", never 0 (AGENTS.md): a month the report marks unknown, a month paid only in part
(under 90 % of its lines that must settle are settled: a delivered line once settled, a customer return once nothing
of its sale is left with us; cancelled, RTO and in-transit lines never decide it), a month with a delivered unit whose style has no cost; a year total with any "-"
month is "-". Ads are not in it: no ads report gives the spend by order month yet.
"""
from __future__ import annotations

import logging
from datetime import date, datetime
from pathlib import Path

import polars as pl

from .workbook import EDGE, LIGHT, TITLE, YELLOW, num

log = logging.getLogger("edots")

NAME = "P&L"
COLS = ["GROSS SALE", "LESS RETURNS", "NET SALE", "LESS PORTAL CHARGES", "NET RECEIVED", "LESS PRODUCT COST",
        "GROSS PROFIT", "GROSS PROFIT %"]
SKU_COLS = ["SKU", "NET QTY", "NET SALE", "NET RECEIVED", "LESS PRODUCT COST", "GROSS PROFIT", "GROSS PROFIT %"]
PARTLY = 0.90                       # a month with fewer of its sold lines settled is paid only in part: "-"
DASH = "-"
DONE = 1.0                          # rupees: a return with at most this left settled has had its money taken back
_COSTS: dict[str, tuple[dict[str, float], str]] = {}


def file_name(portal: str, m0, m1) -> str:
    return f"{portal} {NAME} {m0:%b-%y} TO {m1:%b-%y}".upper() + ".xlsx"


def costs(work: Path) -> tuple[dict[str, float], str]:
    """FINAL COST per style (FINAL MY SKU, upper case) and where it came from: the MasterSheet's COST column, where the
    owner keeps the costs (21 Dec 2026); the owner's merged cost sheet only when COST_SHEET_ID is set (the MasterSheet's
    COST still the fallback); else none. Read once a run."""
    key = str(work)
    if key in _COSTS:
        return _COSTS[key]
    from ..core import master_sheet as ms
    from ..core.config import env, required
    from ..core.drive import DriveFile
    from ..master_sheet import cost_sheet
    if not env("COST_SHEET_ID"):
        # the owner keeps the costs in the MasterSheet's COST column (21 Dec 2026): that is the source, not a fallback
        try:
            found = cost_sheet.saved(ms.download(Path(work)))
            out = (found, f"Costs: the MasterSheet's COST column, {len(found):,} styles with a cost")
        except Exception as exc:  # noqa: BLE001 - no cost at all: cost and profit are "-"
            log.warning("P&L: MasterSheet costs not read: %s", exc)
            out = ({}, f"MasterSheet costs not read ({str(exc)[:100]}): product cost and profit are -")
        _COSTS[key] = out
        return out
    try:
        found, twice = cost_sheet.parse(DriveFile(required("COST_SHEET_ID")).download(Path(work) / "pnl cost.xlsx"))
        out = (found, f"Cost sheet: {len(found):,} styles with a cost"
               + (f"; {len(twice)} with two different costs left out" if twice else ""))
    except Exception as exc:  # noqa: BLE001 - the MasterSheet keeps a copy of the same costs
        log.warning("P&L: cost sheet not read: %s", exc)
        try:
            found = cost_sheet.saved(ms.download(Path(work)))
            out = (found, f"Cost sheet not read ({str(exc)[:100]}): the MasterSheet's COST used, {len(found):,} styles")
        except Exception as exc2:  # noqa: BLE001 - no cost at all: cost and profit are "-"
            log.warning("P&L: MasterSheet costs not read: %s", exc2)
            out = ({}, "No cost read (cost sheet and MasterSheet): product cost and profit are -")
    _COSTS[key] = out
    return out


def _style(e: pl.Expr) -> pl.Expr:
    return e.cast(pl.Utf8).fill_null("").str.strip_chars().str.to_uppercase()


def lines(rep, cost_map: dict[str, float]) -> pl.DataFrame:
    """One row per order line: month, style, qty, value, settlement counted as received, unit cost."""
    raw = rep.raw
    received = (pl.lit(True) if rep.recv_all else pl.col("FINAL STATUS").is_in(["Delivered", "Customer Return"]))
    # is the month's money in? Asked of the lines that must settle: a delivered line is paid once settled; a customer
    # return is done once nothing of its sale is left with us (no settlement, or the money taken back: at most 1).
    # Cancelled / RTO / in-transit lines never decide it, even where their charges count as received.
    sold = pl.col("FINAL STATUS").is_in(["Delivered", "Customer Return"])
    settled = (num(pl.col(rep.settle)) if rep.settle else pl.lit(None, dtype=pl.Float64))
    present = (pl.col(rep.settle).cast(pl.Float64, strict=False).fill_nan(None).is_not_null() if rep.settle
               else pl.lit(False))
    sku = _style(pl.col("FINAL MY SKU")) if "FINAL MY SKU" in raw.columns else pl.lit("")
    my = _style(pl.col("MY SKU")) if "MY SKU" in raw.columns else pl.lit("")
    style = pl.when(sku != "").then(sku).otherwise(my.str.replace(r"-[^-]*$", ""))
    look = (lambda e: e.replace_strict(cost_map, default=None, return_dtype=pl.Float64)) if cost_map else \
        (lambda e: pl.lit(None, dtype=pl.Float64))
    return raw.select(
        pl.col("ORDER MONTH").cast(pl.Date, strict=False).alias("M"),
        style.alias("STYLE"),
        num(pl.col("QTY")).alias("QTY"),
        (num(pl.col(rep.value)) if rep.value else pl.lit(None, dtype=pl.Float64)).alias("VALUE"),
        (pl.col("FINAL STATUS") == "Delivered").fill_null(False).alias("NET"),
        (pl.when(received).then(num(pl.col(rep.settle))).otherwise(0.0) if rep.settle
         else pl.lit(None, dtype=pl.Float64)).alias("RECV"),
        (pl.when(pl.col("FINAL STATUS") == "Delivered").then(present)
           .otherwise(pl.lit(bool(rep.settle)) & (~present | (settled <= DONE)))).alias("PAID"),
        sold.alias("SOLD"),
        pl.coalesce(look(style), look(my)).alias("COST"),
    ).filter(pl.col("M").is_not_null())


def _months(unknown: dict, *keys) -> set:
    out = set()
    for k in keys:
        out |= {m.date() if isinstance(m, datetime) else m for m in unknown.get(k, set())}
    return out


def month_rows(rep, df: pl.DataFrame) -> tuple[list[dict], dict[str, list]]:
    """P&L figures per order month (None = not known) and the months left "-" by reason."""
    u = rep.unknown or {}
    no_value = rep.value is None
    gross_x = _months(u, "gv", "gq")
    net_x = _months(u, "nv", "nq")
    recv_x = _months(u, "recv")
    by = (df.group_by("M").agg(
        gross=pl.col("VALUE").sum(), net=pl.col("VALUE").filter(pl.col("NET")).sum(),
        recv=pl.col("RECV").sum(), units=pl.col("QTY").filter(pl.col("NET")).sum(),
        cost=(pl.col("COST") * pl.col("QTY")).filter(pl.col("NET")).sum(),
        nocost=pl.col("QTY").filter(pl.col("NET") & pl.col("COST").is_null()).sum(),
        paid=pl.col("PAID").filter(pl.col("SOLD")).mean())
        .sort("M"))
    why: dict[str, list] = {"sale": [], "payment": [], "part": [], "cost": []}
    rows = []
    for r in by.iter_rows(named=True):
        m = r["M"]
        gross = None if no_value or m in gross_x else r["gross"]
        net = None if no_value or m in net_x else r["net"]
        if net is None or gross is None:
            why["sale"].append(m)
        if not rep.settle or m in recv_x:
            recv = None
            why["payment"].append(m)
        elif (r["paid"] or 0.0) < PARTLY:
            recv = None
            why["part"].append(m)
        else:
            recv = r["recv"]
        if r["nocost"] or m in net_x:
            cost = None
            if r["nocost"]:
                why["cost"].append(m)
        else:
            cost = r["cost"]
        rows.append(figures(m, gross, net, recv, cost))
    return rows, why


def _r2(x):
    """Rupees to the paisa, as Polars rounds (half to even on x * 100): no 702464.710000001 in the sheet."""
    return None if x is None else round(x * 100) / 100


def figures(m, gross, net, recv, cost) -> dict:
    sub = lambda a, b: None if a is None or b is None else a - b  # noqa: E731
    profit = sub(recv, cost)
    return {"M": m, "GROSS SALE": _r2(gross), "LESS RETURNS": _r2(sub(net, gross)), "NET SALE": _r2(net),
            "LESS PORTAL CHARGES": _r2(sub(recv, net)), "NET RECEIVED": _r2(recv),
            "LESS PRODUCT COST": None if cost is None else _r2(-cost), "GROSS PROFIT": _r2(profit),
            "GROSS PROFIT %": profit / net if profit is not None and net else None}


def fy(m: date) -> int:
    """The financial year a month is in, by its first year (Apr-26 -> 2026)."""
    return m.year if m.month >= 4 else m.year - 1


def total(rows: list[dict]) -> dict:
    """A year's total: the sum of its months; "-" where any month is "-" (a part would be a wrong figure)."""
    def add(col):
        vals = [r[col] for r in rows]
        return None if any(v is None for v in vals) else sum(vals)
    gross, net, recv = add("GROSS SALE"), add("NET SALE"), add("NET RECEIVED")
    cost = add("LESS PRODUCT COST")
    return figures(None, gross, net, recv, None if cost is None else -cost)


def fy_label(year: int, months: list[date]) -> str:
    first, last = min(months), max(months)
    full = first == date(year, 4, 1) and last == date(year + 1, 3, 1)
    span = "" if full else f" ({first:%b-%y} TO {last:%b-%y})".upper()
    return f"TOTAL FY {year}-{(year + 1) % 100:02d}{span}"


def sku_rows(rep, df: pl.DataFrame, months: list[dict]) -> tuple[list[dict], str]:
    """The latest financial year by style, over its months whose sale and payment are known."""
    if not months:
        return [], ""
    year = fy(months[-1]["M"])
    ok = [r["M"] for r in months if fy(r["M"]) == year and r["NET SALE"] is not None and r["NET RECEIVED"] is not None]
    if not ok:
        return [], f"FY {year}-{(year + 1) % 100:02d}: no month with its sale and payment known"
    by = (df.filter(pl.col("M").is_in(ok))
            .with_columns(pl.when(pl.col("STYLE") == "").then(pl.lit("(NOT IN THE SKU MASTER)")).otherwise("STYLE").alias("STYLE"))
            .group_by("STYLE").agg(
                units=pl.col("QTY").filter(pl.col("NET")).sum(), net=pl.col("VALUE").filter(pl.col("NET")).sum(),
                recv=pl.col("RECV").sum(), cost=(pl.col("COST") * pl.col("QTY")).filter(pl.col("NET")).sum(),
                nocost=pl.col("QTY").filter(pl.col("NET") & pl.col("COST").is_null()).sum())
            .sort(["net", "STYLE"], descending=[True, False]))
    out = []
    for r in by.iter_rows(named=True):
        cost = None if r["nocost"] else r["cost"]
        f = figures(None, None, r["net"], r["recv"], cost)
        out.append({"SKU": r["STYLE"], "NET QTY": r["units"], "NET SALE": r["net"], "NET RECEIVED": r["recv"],
                    "LESS PRODUCT COST": f["LESS PRODUCT COST"], "GROSS PROFIT": f["GROSS PROFIT"],
                    "GROSS PROFIT %": f["GROSS PROFIT %"]})
    names = ", ".join(f"{m:%b-%y}" for m in sorted(ok))
    return out, f"FY {year}-{(year + 1) % 100:02d}, months with sale and payment known: {names}"


def missing_costs(df: pl.DataFrame, limit: int = 50) -> list[tuple[str, float]]:
    """Styles sold (delivered) without a cost, most units first."""
    miss = (df.filter(pl.col("NET") & pl.col("COST").is_null())
              .group_by("STYLE").agg(pl.col("QTY").sum()).sort(["QTY", "STYLE"], descending=[True, False]))
    return [(s or "(NOT IN THE SKU MASTER)", q) for s, q in miss.head(limit).iter_rows()]


def _shadow(rep, cost_map, months, why, skus, sku_note, df) -> None:
    """The Rust shadow (rust/docs/shadows.md): what the P&L rules read and answered."""
    from ..core import rust_shadow
    rec = rust_shadow.rec()
    if not rec.on:
        return
    used = [c for c in ["ORDER MONTH", "FINAL STATUS", "QTY", "FINAL MY SKU", "MY SKU", rep.value, rep.settle]
            if c and c in rep.raw.columns]
    styles = set(df["STYLE"].to_list())
    if "MY SKU" in rep.raw.columns:
        styles |= set(rep.raw["MY SKU"].cast(pl.Utf8).fill_null("").str.strip_chars().str.to_uppercase().to_list())
    years = [[fy_label(y, [x["M"] for x in months if fy(x["M"]) == y]), total([x for x in months if fy(x["M"]) == y])]
             for y in sorted({fy(x["M"]) for x in months})]
    rec.add("pnl", {"portal": rep.portal, "value": rep.value, "settle": rep.settle, "recv_all": bool(rep.recv_all),
                    "unknown": {k: sorted(_months(rep.unknown or {}, k)) for k in ("gv", "gq", "nv", "nq", "recv")},
                    "raw": rep.raw.select(used), "costs": {k: v for k, v in cost_map.items() if k in styles},
                    "months": months, "why": why, "years": years, "skus": skus, "sku_note": sku_note,
                    "missing": missing_costs(df)})


def write(rep, path: Path, cost_map: dict[str, float], cost_note: str) -> Path:
    """The portal's P&L workbook at path."""
    import xlsxwriter
    df = lines(rep, cost_map)
    months, why = month_rows(rep, df)
    skus, sku_note = sku_rows(rep, df, months)
    try:
        _shadow(rep, cost_map, months, why, skus, sku_note, df)
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("P&L shadow not recorded: %s", exc)
    path.parent.mkdir(parents=True, exist_ok=True)
    wb = xlsxwriter.Workbook(str(path))
    base = {"font_name": "Calibri", "font_size": 10, "font_color": "#000000", "valign": "vcenter", "align": "left"}
    box = {"border": 1, "border_color": "#BFBFBF"}
    tot = {"bold": True, "bg_color": LIGHT, "border": 1, "border_color": EDGE}
    f = lambda **k: wb.add_format({**base, **k})  # noqa: E731
    fm = {"hdr": f(bold=True, bg_color=YELLOW, border=1, border_color=EDGE, align="center"),
          "title": f(bold=True, font_size=12, bg_color=TITLE, border=1, border_color=EDGE),
          "txt": f(**box), "amt": f(num_format="#,##0;-#,##0", **box), "pct": f(num_format="0.0%;-0.0%", **box),
          "int": f(num_format="#,##0", **box),
          "ttxt": f(**tot), "tamt": f(num_format="#,##0;-#,##0", **tot), "tpct": f(num_format="0.0%;-0.0%", **tot)}

    def put(ws, r, c, v, kind, bold=False):
        t = "t" if bold else ""
        if v is None:
            ws.write_string(r, c, DASH, fm[t + "txt"])
        else:
            ws.write_number(r, c, v, fm[t + ("amt" if bold and kind == "int" else kind)])

    m0 = min(r["M"] for r in months) if months else None
    m1 = max(r["M"] for r in months) if months else None
    ws = wb.add_worksheet("P&L")
    span = f" {m0:%b-%y} TO {m1:%b-%y}".upper() if months else ""
    ws.merge_range(0, 0, 0, len(COLS), f"{rep.portal} P&L BY ORDER MONTH{span}", fm["title"])
    ws.write_row(2, 0, ["MONTH"] + COLS, fm["hdr"])
    r = 3
    years = sorted({fy(x["M"]) for x in months})
    for i, year in enumerate(years):
        group = [x for x in months if fy(x["M"]) == year]
        for x in group:
            ws.write_string(r, 0, f"{x['M']:%b-%y}", fm["txt"])
            for c, col in enumerate(COLS, 1):
                put(ws, r, c, x[col], "pct" if col.endswith("%") else "amt")
            r += 1
        t = total(group)
        ws.write_string(r, 0, fy_label(year, [x["M"] for x in group]), fm["ttxt"])
        for c, col in enumerate(COLS, 1):
            put(ws, r, c, t[col], "pct" if col.endswith("%") else "amt", bold=True)
        r += 2 if i < len(years) - 1 else 1
    ws.set_column(0, 0, 34)
    ws.set_column(1, len(COLS), 18)
    ws.freeze_panes(3, 1)

    ws = wb.add_worksheet("SKU WISE")
    ws.merge_range(0, 0, 0, len(SKU_COLS) - 1, f"{rep.portal} SKU WISE: {sku_note}" if sku_note else f"{rep.portal} SKU WISE", fm["title"])
    ws.write_row(2, 0, SKU_COLS, fm["hdr"])
    for i, x in enumerate(skus, 3):
        ws.write_string(i, 0, x["SKU"], fm["txt"])
        put(ws, i, 1, x["NET QTY"], "int")
        for c, col in enumerate(SKU_COLS[2:], 2):
            put(ws, i, c, x[col], "pct" if col.endswith("%") else "amt")
    if skus:
        t = len(skus) + 3
        ws.write_string(t, 0, "TOTAL", fm["ttxt"])
        sums = {c: sum(x[c] for x in skus) for c in ("NET QTY", "NET SALE", "NET RECEIVED")}
        cost = None if any(x["LESS PRODUCT COST"] is None for x in skus) else -sum(x["LESS PRODUCT COST"] for x in skus)
        tf = figures(None, None, sums["NET SALE"], sums["NET RECEIVED"], cost)
        put(ws, t, 1, sums["NET QTY"], "amt", bold=True)
        for c, col in enumerate(SKU_COLS[2:], 2):
            put(ws, t, c, tf[col], "pct" if col.endswith("%") else "amt", bold=True)
        ws.autofilter(2, 0, t - 1, len(SKU_COLS) - 1)
    ws.set_column(0, 0, 30)
    ws.set_column(1, len(SKU_COLS) - 1, 18)
    ws.freeze_panes(3, 1)

    ws = wb.add_worksheet("NOTES")
    ws.write_row(0, 0, ["NOTE", "DETAIL"], fm["hdr"])
    names = lambda ms: ", ".join(f"{m:%b-%y}" for m in sorted(ms))  # noqa: E731
    notes = [["Product cost", cost_note],
             ["Ads", "Not in this P&L: no ads report gives the spend by order month yet"],
             ["Portal charges", "Net received less net sale: commission, fees, shipping and the charges on returns"]]
    if rep.value is None:
        notes.append(["Sale not known", "This portal's report has no sale value: sale, charges and profit are -"])
    if why["sale"]:
        notes.append(["Sale not known (-)", names(why["sale"]) + ": the business report marks these months' sale or returns as not known"])
    if why["payment"]:
        notes.append(["Payment not known (-)", names(why["payment"]) + ": no payment report reaches these orders"])
    if why["part"]:
        notes.append(["Payment only in part (-)", names(why["part"]) + f": under {PARTLY:.0%} of the sold lines are settled yet"])
    if why["cost"]:
        notes.append(["Cost missing (-)", names(why["cost"]) + ": some delivered units have no cost; the styles are listed below"])
    for i, row in enumerate(notes, 1):
        ws.write_row(i, 0, row, fm["txt"])
    miss = missing_costs(df)
    if miss:
        r = len(notes) + 2
        ws.write_row(r, 0, ["STYLE WITHOUT A COST", "DELIVERED UNITS"], fm["hdr"])
        for i, (s, q) in enumerate(miss, r + 1):
            ws.write_string(i, 0, s, fm["txt"])
            ws.write_number(i, 1, q, fm["int"])
    ws.set_column(0, 0, 30)
    ws.set_column(1, 1, 110)
    wb.close()
    log.info("P&L of %s: %s", rep.portal, path.name)
    return path
