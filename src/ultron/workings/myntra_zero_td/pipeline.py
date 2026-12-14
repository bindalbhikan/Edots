"""Myntra zero TD (every 2 hours 7 AM - 7 PM, Monday to Saturday): which styles of the MYNTRA ZERO TD UPDATE SHEET
are live on the buyer side (www.myntra.com) with stock and selling at MRP, i.e. with no trade discount on.

The styles: the owner's sheet, Drive AGENT WORK/MYNTRA/MYNTRA ZERO TD SHEETS/MYNTRA ZERO TD UPDATE SHEET.xlsx (moved
there 25 Nov 2026; AGENT WORK/MYNTRA is still read when it is not there), one tab per account (MAIN, DBCC, FMCC, or
"MAIN-SEP-26" ...; ARTICLE TYPE, BRAND, STYLE ID, MY SKU, FINAL SKU, COST, LIQ STYLES), the last tab of each account
read. BRAND / MY SKU / FINAL SKU come from the one SKU master (AGENT WORK/MASTER SHEET/MasterSheet.xlsx, owner, 25 Nov
2026; FINAL SKU = its MASTER STYLE CODE), the sheet's value only where the master has none; an account with no tab
on the sheet (EXIM) is checked for every Myntra style the master has for it. The accounts' styles are then merged and
each style id checked once (owner, 25 Nov 2026), under the first account (MAIN, DBCC, FMCC, EXIM) that has it, with
ACCOUNTS naming every account that has it. Every check is added to MYNTRA ZERO TD
SUMMARY SHEET (history.py: which style was at MRP, how many times, on which days and months).
Every style is looked up on the buyer side (spider.py). A style is
  ZERO TD       every size in stock sells at MRP
  PART ZERO TD  some sizes in stock sell at MRP, others with a discount
  DISCOUNTED    every size in stock sells below MRP
  OUT OF STOCK  no size can be bought
  NOT FOUND     not on Myntra
Telegram gets one message (per account the zero TD styles and their stock, the biggest ones) and
one workbook: a tab per account with its ZERO TD and PART ZERO TD styles, SUMMARY, and NOT CHECKED
when some styles had no answer. The workbook is also kept on Drive:
AGENT WORK/MYNTRA/MYNTRA ZERO TD SHEETS/OCT-26/26-10-26/ZERO TD 26-10-26 10.00 AM.xlsx.

ASP (owner, 10 Dec 2026): the styles of PRICE CHECK SHEET.xlsx (same folder, tab Input: Style ID, TP With GST ...)
are looked up in the same run as the zero TD styles, a style on both sheets once. ASP = the average selling price of
the sizes in stock (no size in stock / not checked: no ASP, never 0). Every workbook has an ASP 999-1100 tab; once a
day (the first run from MYNTRA_ASP_HOUR, 10 AM, or --asp) the ASP workbook (ASP 999-1100 + ALL STYLES ASP) is saved
in the day's folder as ASP 26-10-26.xlsx and sent on Telegram with the styles whose ASP is 999 to 1100.

Tables are Polars: the sheets read by calamine, the checks joined on STYLE ID; the workbook
written by xlsxwriter (a style id is a link to its page).
"""
from __future__ import annotations

from ..portals.myntra import ACCOUNTS as MYNTRA_ACCOUNTS  # the one account list
import argparse
import logging
import time
from datetime import datetime
from pathlib import Path

import polars as pl

from ..core import myntra_shadow, telegram
from ..core.app import run_bot
from ..core.config import csv_list, env, num, output_dir

log = logging.getLogger("bindal.myntra_zero_td")

AREA = "MYNTRA"   # the agent's folder is kept by portal: AGENT WORK/MYNTRA (since 29 Oct 2026)
PRICE_SHEET = "PRICE CHECK SHEET.xlsx"   # in FOLDER: tab Input, Style ID (+ URL, HSN, GST, TP With GST)
SOURCE = "MYNTRA ZERO TD UPDATE SHEET.xlsx"   # in FOLDER (since 25 Nov 2026), else in AGENT WORK/MYNTRA
FOLDER = "MYNTRA ZERO TD SHEETS"   # AGENT WORK/MYNTRA/<FOLDER>/<OCT-26>/<26-10-26>/ZERO TD 26-10-26 10.00 AM.xlsx
ACCOUNTS = list(MYNTRA_ACCOUNTS)
BOT = "myntra-zero-td"
SHEET_COLUMNS = ["ARTICLE TYPE", "BRAND", "STYLE ID", "ACCOUNTS", "MY SKU", "FINAL SKU", "COST", "LIQ STYLES"]
# ACCOUNTS: every account whose tab (or MasterSheet) has the style (merge_accounts); not a column of the sheet
FROM_MASTER = {"BRAND": "Brand", "MY SKU": "MY SKU", "FINAL SKU": "MASTER STYLE CODE"}   # sheet column -> MasterSheet
CHECK_COLUMNS = ["STATUS", "MRP", "SELLING PRICE", "ASP", "SIZES AT MRP", "STOCK AT MRP", "TOTAL STOCK",
                 "SELLER", "LINK"]
CHECK_SCHEMA = {"STYLE ID": pl.Int64, "STATUS": pl.Utf8, "MRP": pl.Float64, "SELLING PRICE": pl.Float64,
                "ASP": pl.Float64, "SIZES AT MRP": pl.Utf8, "STOCK AT MRP": pl.Int64, "TOTAL STOCK": pl.Int64, "SELLER": pl.Utf8,
                "LINK": pl.Utf8, "ERROR": pl.Utf8}
FLAGGED = ("ZERO TD", "PART ZERO TD")
ALL_TAB = "ALL ACCOUNTS"
TOP = 5               # styles named per account in the message
MAX_UNCHECKED = 0.05  # more styles than this without an answer fails the run
SKU = pl.coalesce("FINAL SKU", "MY SKU").alias("SKU")
ASP_TAB = "ASP 999-1100"
ASP_COLUMNS = ["STYLE ID", "IN", "ACCOUNTS", "BRAND", "SKU", "STATUS", "MRP", "ASP", "SELLING PRICE", "TP WITH GST",
               "TOTAL STOCK", "LINK"]


def _style_id(col: str) -> pl.Expr:
    return pl.col(col).cast(pl.Utf8).str.strip_chars().cast(pl.Float64, strict=False).cast(pl.Int64).alias("STYLE ID")


def read_source(path: Path, accounts: list[str]) -> dict[str, pl.DataFrame]:
    """{account: its tab's rows (SHEET_COLUMNS), one per style id}; the last tab of each account wins. An account
    with no tab is left out (named in the log)."""
    tabs = pl.read_excel(path, sheet_id=0, engine="calamine", raise_if_empty=False)
    out: dict[str, pl.DataFrame] = {}
    for title, df in tabs.items():
        account = str(title).split("-")[0].strip().upper()
        if account not in accounts:
            continue
        df = df.rename({c: str(c).strip().upper() for c in df.columns})
        if "STYLE ID" not in df.columns:
            log.warning("Tab %s has no STYLE ID column: skipped", title)
            continue
        df = (df.with_columns(_style_id("STYLE ID")).filter(pl.col("STYLE ID").is_not_null())
                .unique("STYLE ID", keep="first", maintain_order=True))
        out[account] = df.select(*[pl.col(c) if c in df.columns else pl.lit(None).alias(c) for c in SHEET_COLUMNS])
        log.info("%s: %d styles from tab %s", account, out[account].height, title)
    for a in accounts:
        if a not in out:
            log.warning("%s has no %s tab", SOURCE, a)
    return out


def master_styles(path: Path, accounts: list[str]) -> dict[str, pl.DataFrame]:
    """{account: its Myntra styles in the MasterSheet at path, in SHEET_COLUMNS, one row per style id (the first
    value its listings give)}. Only MASTER DATA: a listing OMSGuru dropped is not taken."""
    from ..core import master_sheet as ms
    MYNTRA_ACCOUNT = ms.MYNTRA_ACCOUNT
    df = ms.read(path, removed=False)
    if "MYNTRA STYLE ID" not in df.columns or "Channel Name" not in df.columns:
        raise RuntimeError(f"{ms.FILE} has no MYNTRA STYLE ID / Channel Name column")
    channel = pl.col("Channel Name").cast(pl.Utf8).str.strip_chars().str.to_uppercase()
    df = (df.with_columns(_style_id("MYNTRA STYLE ID"),
                          channel.replace_strict(MYNTRA_ACCOUNT, default=None).alias("ACCOUNT"),
                          *[(pl.col(m) if m in df.columns else pl.lit(None)).cast(pl.Utf8).alias(c)
                            for c, m in FROM_MASTER.items()])
            .filter(pl.col("STYLE ID").is_not_null() & pl.col("ACCOUNT").is_in(accounts)))
    out = {}
    for account in accounts:
        rows = (df.filter(pl.col("ACCOUNT") == account).group_by("STYLE ID", maintain_order=True)
                  .agg(*[pl.col(c).drop_nulls().first() for c in FROM_MASTER]))
        if rows.height:
            out[account] = rows.with_columns(*[pl.lit(None).alias(c) for c in SHEET_COLUMNS
                                               if c not in rows.columns]).select(SHEET_COLUMNS)
    return out


def with_master(sheets: dict[str, pl.DataFrame], master: dict[str, pl.DataFrame]) -> dict[str, pl.DataFrame]:
    """The sheet's styles with BRAND / MY SKU / FINAL SKU from the master (the sheet's own where the master has
    none); an account with no tab on the sheet: every style the master has for it."""
    out = {}
    for account, df in sheets.items():
        m = master.get(account)
        if m is None:
            out[account] = df
            continue
        m = m.select("STYLE ID", *[pl.col(c).alias(f"_m_{c}") for c in FROM_MASTER])
        out[account] = (df.join(m, on="STYLE ID", how="left", maintain_order="left")
                          .with_columns(*[pl.coalesce(f"_m_{c}", pl.col(c).cast(pl.Utf8)).alias(c) for c in FROM_MASTER])
                          .select(SHEET_COLUMNS))
    for account, m in master.items():
        if account not in out:
            out[account] = m
            log.info("%s: no tab on the zero TD sheet, %d styles from the MasterSheet", account, m.height)
    return out


def merge_accounts(sheets: dict[str, pl.DataFrame], order: list[str]) -> dict[str, pl.DataFrame]:
    """Every account's styles merged, each style id once (owner, 25 Nov 2026: a style on two or three accounts is
    checked once): it stays with the first account in `order` that has it, ACCOUNTS names every account that has it.
    The buyer side shows a style, not an account, so one check answers for all of them."""
    names = [a for a in order if a in sheets] + [a for a in sheets if a not in order]
    every = pl.concat([sheets[a].with_columns(pl.lit(a).alias("_ACCOUNT")) for a in names], how="diagonal_relaxed")
    accounts = every.group_by("STYLE ID", maintain_order=True).agg(pl.col("_ACCOUNT").str.join(", ").alias("ACCOUNTS"))
    first = every.unique("STYLE ID", keep="first", maintain_order=True).drop("ACCOUNTS", strict=False)
    first = first.join(accounts, on="STYLE ID", how="left", maintain_order="left")
    log.info("Styles of %s merged: %d rows, %d styles once each (%d duplicates not checked again)",
             ", ".join(names), every.height, first.height, every.height - first.height)
    return {a: rows.select(SHEET_COLUMNS) for a in names
            if (rows := first.filter(pl.col("_ACCOUNT") == a)).height}


def lookup(ids: list[int]) -> dict[int, dict | str]:
    """Each style's buyer-side answer: straight from www.myntra.com, and through the ULTRON app's Agent mode
    (core/phone.py, the Android app on a mobile line) when myntra.com refuses this machine (403 on
    GitHub's runners) or MYNTRA_ZERO_TD_VIA=phone. The phone answers the same "style" object,
    cut down to what check() reads."""
    from ..core import phone
    from .spider import fetch
    via = (env("MYNTRA_ZERO_TD_VIA") or "").lower()
    answers: dict[int, dict | str] = {}
    if via != "phone":
        answers = fetch(ids, num("MYNTRA_ZERO_TD_CONCURRENCY", 8))
        refused = sum(1 for a in answers.values() if a == "HTTP 403")
        if refused < len(ids) / 2:
            return answers
        log.warning("www.myntra.com refused this machine (%d of %d styles HTTP 403): asking the ULTRON app's Agent mode",
                    refused, len(ids))
    wait = num("MYNTRA_ZERO_TD_PHONE_MINUTES", 40)
    deadline = time.monotonic() + wait * 60
    pending = [i for i in ids if not isinstance(answers.get(i), dict) and answers.get(i) != "NOT FOUND"]
    if not pending:
        return answers
    try:
        got = phone.run_job("myntra_style", pending, wait_minutes=wait)
    except phone.PhoneUnavailable:
        if len(pending) == len(ids):
            raise
        log.warning("Phone unavailable; keeping %d styles already checked", len(ids) - len(pending))
        answers.update({i: "no answer from the phone" for i in pending})
        return answers
    answers.update({i: got.get(str(i), "no answer from the phone") for i in pending})
    # the phone's line drops for a while (UnknownHostException) or myntra.com refuses a burst
    # (HTTP 403): the styles without an answer are asked for again after a pause
    for again in range(int(num("MYNTRA_ZERO_TD_PHONE_RETRIES", 2))):
        missing = [i for i, a in answers.items() if not isinstance(a, dict) and a != "NOT FOUND"]
        if not missing:
            break
        pause = 60 * (again + 1)
        if deadline - time.monotonic() <= pause:
            log.warning("Phone retry skipped: the shared lookup time budget is exhausted")
            break
        log.warning("%d styles without an answer from the phone: asking again in %d s", len(missing), pause)
        time.sleep(pause)
        try:
            got = phone.run_job("myntra_style", missing, wait_minutes=(deadline - time.monotonic()) / 60)
        except phone.PhoneUnavailable as exc:
            log.warning("Phone retry not done: %s", exc)
            break
        answers.update({i: got[str(i)] for i in missing if str(i) in got})
    return answers


def check(answer: dict | str) -> dict:
    """The CHECK_COLUMNS of one style from its buyer-side answer."""
    from .spider import sizes_in_stock
    if not isinstance(answer, dict):
        return {"STATUS": answer if answer == "NOT FOUND" else "NOT CHECKED", "ERROR": answer}
    sizes = sizes_in_stock(answer)
    at_mrp = [s for s in sizes if s["price"] >= s["mrp"] > 0]
    if not sizes:
        status = "OUT OF STOCK"
    elif len(at_mrp) == len(sizes):
        status = "ZERO TD"
    elif at_mrp:
        status = "PART ZERO TD"
    else:
        status = "DISCOUNTED"
    sellers = ", ".join(sorted({str(s.get("displayName") or s.get("sellerName") or "").strip()
                                for s in answer.get("sellers") or []} - {""}))
    return {"STATUS": status,
            "MRP": max((s["mrp"] for s in sizes), default=answer.get("mrp")),
            "SELLING PRICE": min((s["price"] for s in sizes), default=None),
            "ASP": round(sum(s["price"] for s in sizes) / len(sizes), 2) if sizes else None,
            "SIZES AT MRP": ", ".join(s["size"] for s in at_mrp),
            "STOCK AT MRP": sum(s["stock"] for s in at_mrp),
            "TOTAL STOCK": sum(s["stock"] for s in sizes),
            "SELLER": sellers,
            "LINK": f"https://www.myntra.com/{answer.get('id')}"}


def with_checks(sheets: dict[str, pl.DataFrame], found: dict[int, dict]) -> dict[str, pl.DataFrame]:
    """Each style's sheet row with its check (CHECK_COLUMNS and ERROR; a field it has none of is empty)."""
    checks = pl.DataFrame([{"STYLE ID": i, **c} for i, c in found.items()], schema=CHECK_SCHEMA, strict=False)
    return {a: df.join(checks, on="STYLE ID", how="left", maintain_order="left") for a, df in sheets.items()}


def read_price_sheet(path: Path) -> pl.DataFrame:
    """PRICE CHECK SHEET's styles: STYLE ID, TP WITH GST; one row per style id (the first)."""
    tabs = pl.read_excel(path, sheet_id=0, engine="calamine", raise_if_empty=False)
    df = next((t for n, t in tabs.items() if str(n).strip().upper() == "INPUT"), next(iter(tabs.values())))
    df = df.rename({c: str(c).strip().upper() for c in df.columns})
    if "STYLE ID" not in df.columns:
        raise RuntimeError(f"{PRICE_SHEET} has no Style ID column")
    tp = (pl.col("TP WITH GST").cast(pl.Utf8).str.strip_chars().cast(pl.Float64, strict=False)
          if "TP WITH GST" in df.columns else pl.lit(None, pl.Float64))
    return (df.select(_style_id("STYLE ID"), tp.alias("TP WITH GST")).filter(pl.col("STYLE ID").is_not_null())
              .unique("STYLE ID", keep="first", maintain_order=True))


def asp_table(checked: dict[str, pl.DataFrame], price: pl.DataFrame | None, found: dict[int, dict],
              master: dict[str, pl.DataFrame] | None = None) -> pl.DataFrame:
    """Every style checked, once (zero TD sheet first, then the PRICE CHECK SHEET's own), with its ASP; IN says which
    sheet has it (ZERO TD SHEET, PRICE CHECK, BOTH). The zero TD sheet's order, then the price sheet's."""
    zero = pl.concat([df.select("STYLE ID", "ACCOUNTS", "BRAND", SKU) for df in checked.values()],
                     how="diagonal_relaxed") if checked else pl.DataFrame(schema={"STYLE ID": pl.Int64})
    price = price if price is not None else pl.DataFrame(schema={"STYLE ID": pl.Int64, "TP WITH GST": pl.Float64})
    rows = (zero.join(price, on="STYLE ID", how="full", coalesce=True, maintain_order="left_right")
                .with_columns(pl.when(pl.col("STYLE ID").is_in(zero["STYLE ID"].implode())
                                      & pl.col("STYLE ID").is_in(price["STYLE ID"].implode())).then(pl.lit("BOTH"))
                              .when(pl.col("STYLE ID").is_in(zero["STYLE ID"].implode())).then(pl.lit("ZERO TD SHEET"))
                              .otherwise(pl.lit("PRICE CHECK")).alias("IN"))
                .unique("STYLE ID", keep="first", maintain_order=True))
    if master:   # a style only on the price sheet: ACCOUNTS / BRAND / SKU from the MasterSheet
        m = (pl.concat([df.with_columns(pl.lit(a).alias("_A")) for a, df in master.items()], how="diagonal_relaxed")
               .group_by("STYLE ID", maintain_order=True)
               .agg(pl.col("_A").unique(maintain_order=True).str.join(", ").alias("_ACCOUNTS"),
                    pl.col("BRAND").drop_nulls().first().alias("_BRAND"),
                    pl.coalesce("FINAL SKU", "MY SKU").drop_nulls().first().alias("_SKU")))
        rows = (rows.join(m, on="STYLE ID", how="left", maintain_order="left")
                    .with_columns(*[pl.coalesce(c, f"_{c}").alias(c) for c in ("ACCOUNTS", "BRAND", "SKU")])
                    .drop("_ACCOUNTS", "_BRAND", "_SKU"))
    checks = pl.DataFrame([{"STYLE ID": i, **c} for i, c in found.items()], schema=CHECK_SCHEMA, strict=False)
    rows = rows.join(checks, on="STYLE ID", how="left", maintain_order="left")
    return rows.select(*[pl.col(c) if c in rows.columns else pl.lit(None).alias(c) for c in ASP_COLUMNS])


def asp_band(asp: pl.DataFrame) -> pl.DataFrame:
    """The styles whose ASP is from MYNTRA_ASP_LOW (999) to MYNTRA_ASP_HIGH (1100), both included; highest ASP first."""
    low, high = num("MYNTRA_ASP_LOW", 999), num("MYNTRA_ASP_HIGH", 1100)
    return asp.filter(pl.col("ASP").is_between(low, high)).sort("ASP", descending=True, maintain_order=True)


def flagged_of(df: pl.DataFrame) -> pl.DataFrame:
    """The zero TD / part zero TD styles, most stock at MRP first (equal stock: the sheet's order)."""
    return df.filter(pl.col("STATUS").is_in(FLAGGED)).sort("STOCK AT MRP", descending=True, nulls_last=True,
                                                         maintain_order=True)


def write_tab(wb, name: str, df: pl.DataFrame, link: str | None, head, link_f, when_f):
    """One tab: a red header, the rows, the style id as a link to its page, filter, frozen header, widths."""
    ws = wb.add_worksheet(name)
    widths = [len(c) + 2 for c in df.columns]
    for j, c in enumerate(df.columns):
        ws.write_string(0, j, c, head)
    for i, row in enumerate(df.iter_rows(), start=1):
        for j, v in enumerate(row):
            if i < 200:
                widths[j] = max(widths[j], len(str(v or "")) + 2)
            if v is None or (isinstance(v, float) and v != v):
                continue
            if df.columns[j] == link:
                ws.write_url(i, j, f"https://www.myntra.com/{v}", link_f, string=str(v))
            elif isinstance(v, datetime):
                ws.write_datetime(i, j, v, when_f)
            elif isinstance(v, bool):
                ws.write_boolean(i, j, v)
            elif isinstance(v, (int, float)):
                ws.write_number(i, j, v)
            else:
                ws.write_string(i, j, str(v))
    for j, w in enumerate(widths):
        ws.set_column(j, j, min(45, max(10, w)))
    ws.freeze_panes(1, 0)
    if df.width:
        ws.autofilter(0, 0, df.height, df.width - 1)
    return ws


def write_workbook(path: Path, checked: dict[str, pl.DataFrame], when: datetime,
                   asp: pl.DataFrame | None = None) -> Path:
    """The workbook sent on Telegram: SUMMARY, ALL ACCOUNTS (every account's zero TD styles together:
    STYLE ID, SKU, SELLING PRICE, each style once), a tab per account (its zero TD styles, most
    stock at MRP first) and NOT CHECKED."""
    import xlsxwriter
    summary = pl.DataFrame([summarise(a, df) for a, df in checked.items()])
    flagged = {a: flagged_of(df).select(SHEET_COLUMNS + CHECK_COLUMNS) for a, df in checked.items()}
    merged = (pl.concat(list(flagged.values()), how="diagonal_relaxed")
              .select("STYLE ID", SKU, "SELLING PRICE").unique("STYLE ID", keep="first", maintain_order=True))
    unchecked = pl.concat([df.filter(pl.col("STATUS") == "NOT CHECKED")
                             .select(pl.lit(a).alias("ACCOUNT"), "STYLE ID", "MY SKU", "ERROR")
                           for a, df in checked.items()], how="diagonal_relaxed")
    path.parent.mkdir(parents=True, exist_ok=True)
    wb = xlsxwriter.Workbook(str(path), {"strings_to_numbers": False, "strings_to_formulas": False,
                                         "strings_to_urls": False, "nan_inf_to_errors": True})
    looks = (wb.add_format({"bold": True, "font_color": "#FFFFFF", "bg_color": "#C0392B", "pattern": 1}),
             wb.add_format({"font_color": "#0563C1", "underline": 1}), wb.add_format({"num_format": "yyyy-mm-dd hh:mm:ss"}))
    ws = write_tab(wb, "SUMMARY", summary, None, *looks)
    ws.write_string(summary.height + 2, 0, f"Checked on www.myntra.com at {when:%d %b %Y %I:%M %p} IST")
    tabs = [["SUMMARY", summary], [ALL_TAB, merged], *[[a, df] for a, df in flagged.items()]]
    write_tab(wb, ALL_TAB, merged, "STYLE ID", *looks)
    for account, df in flagged.items():
        write_tab(wb, account, df, "STYLE ID", *looks)
    if asp is not None:
        write_tab(wb, ASP_TAB, asp_band(asp), "STYLE ID", *looks)
        tabs.append([ASP_TAB, asp_band(asp)])
    if unchecked.height:
        write_tab(wb, "NOT CHECKED", unchecked, None, *looks)
        tabs.append(["NOT CHECKED", unchecked])
    myntra_shadow.rec(BOT).put("book", tabs)   # Rust shadow (rust/docs/myntra.md): the workbook's tabs
    wb.close()
    return path


def write_asp_workbook(path: Path, asp: pl.DataFrame, when: datetime) -> Path:
    """The daily ASP workbook: ASP 999-1100 and ALL STYLES ASP (every style checked once, with its ASP)."""
    import xlsxwriter
    path.parent.mkdir(parents=True, exist_ok=True)
    wb = xlsxwriter.Workbook(str(path), {"strings_to_numbers": False, "strings_to_formulas": False,
                                         "strings_to_urls": False, "nan_inf_to_errors": True})
    looks = (wb.add_format({"bold": True, "font_color": "#FFFFFF", "bg_color": "#1F618D", "pattern": 1}),
             wb.add_format({"font_color": "#0563C1", "underline": 1}), wb.add_format({"num_format": "yyyy-mm-dd hh:mm:ss"}))
    band = asp_band(asp)
    ws = write_tab(wb, ASP_TAB, band, "STYLE ID", *looks)
    ws.write_string(band.height + 2, 0, f"Checked on www.myntra.com at {when:%d %b %Y %I:%M %p} IST; "
                                        "ASP = average selling price of the sizes in stock")
    write_tab(wb, "ALL STYLES ASP", asp, "STYLE ID", *looks)
    wb.close()
    return path


def asp_message(asp: pl.DataFrame, when: datetime) -> str:
    """The daily Telegram text of the ASP band."""
    band = asp_band(asp)
    low, high = num("MYNTRA_ASP_LOW", 999), num("MYNTRA_ASP_HIGH", 1100)
    priced = asp.filter(pl.col("ASP").is_not_null()).height
    out = [f"💰 <b>Myntra ASP {low:g}-{high:g} · {when:%d %b, %I:%M %p}</b>", "",
           f"{band.height:,} styles with ASP ₹{low:g}-{high:g} (of {priced:,} in stock, {asp.height:,} checked)"]
    for name, n in band.group_by("IN").len().sort("len", descending=True).iter_rows():
        out.append(f"• {name}: {n:,}")
    for s in band.head(10).iter_rows(named=True):
        sku = telegram.esc(str(s["SKU"] or "")[:22])
        out.append(f'• <a href="{s["LINK"]}">{s["STYLE ID"]}</a> {sku}: ASP ₹{s["ASP"]:,.0f}, MRP ₹{s["MRP"] or 0:,.0f}')
    missing = asp.filter(pl.col("STATUS") == "NOT CHECKED").height
    if missing:
        out.append(f"⚠️ {missing} styles not checked (no answer): no ASP")
    out.append("Full list in the sheet attached")
    return "\n".join(out)


def asp_file_name(when: datetime) -> str:
    return f"ASP {when:%d-%m-%y}.xlsx"


def asp_due(when: datetime, force: bool) -> bool:
    """The ASP workbook goes out once a day: the first run from MYNTRA_ASP_HOUR (10) whose day folder has no ASP file."""
    if force:
        return True
    if when.hour < num("MYNTRA_ASP_HOUR", 10):
        return False
    from ..core.drive import agent_folder
    day = agent_folder(AREA, create=True).subfolder(FOLDER, create=True).subfolder(f"{when:%b-%y}".upper())
    day = day.subfolder(f"{when:%d-%m-%y}") if day else None
    return not (day and asp_file_name(when) in day.children())


def price_sheet(dest: Path) -> Path | None:
    """PRICE CHECK SHEET.xlsx from AGENT WORK/MYNTRA/MYNTRA ZERO TD SHEETS; None when it is not there."""
    from ..core.drive import agent_folder
    folder = agent_folder(AREA, create=True).subfolder(FOLDER)
    return folder.download(PRICE_SHEET, dest / PRICE_SHEET) if folder else None


def summarise(account: str, df: pl.DataFrame) -> dict:
    status = dict(df.group_by("STATUS").len().iter_rows())
    return {"ACCOUNT": account, "STYLES": df.height, "ZERO TD": status.get("ZERO TD", 0),
            "PART ZERO TD": status.get("PART ZERO TD", 0), "STOCK AT MRP": int(df["STOCK AT MRP"].fill_null(0).sum()),
            "DISCOUNTED": status.get("DISCOUNTED", 0), "OUT OF STOCK": status.get("OUT OF STOCK", 0),
            "NOT FOUND": status.get("NOT FOUND", 0), "NOT CHECKED": status.get("NOT CHECKED", 0)}


def message(checked: dict[str, pl.DataFrame], when: datetime, times: dict | None = None) -> str:
    """The Telegram text; times: style id -> times at MRP this month (MYNTRA ZERO TD SUMMARY SHEET)."""
    rows = [summarise(a, df) for a, df in checked.items()]
    flagged = sum(r["ZERO TD"] + r["PART ZERO TD"] for r in rows)
    out = [f"🏷 <b>Myntra zero TD · {when:%d %b, %I:%M %p}</b>", ""]
    out.append(f"⚠️ {flagged} styles live at MRP" if flagged else "✅ No style live at MRP")
    for r, (account, df) in zip(rows, checked.items()):
        n = r["ZERO TD"] + r["PART ZERO TD"]
        out += ["", f"<b>{account}</b>: {n} at MRP" + (f" ({r['PART ZERO TD']} some sizes)" if r["PART ZERO TD"] else "")
                + (f", {r['STOCK AT MRP']:,} pcs" if n else "")]
        for s in flagged_of(df).with_columns(SKU).head(TOP).iter_rows(named=True):
            sku = telegram.esc(str(s["SKU"] or "")[:22])
            n = (times or {}).get(s["STYLE ID"])
            out.append(f'• <a href="{s["LINK"]}">{s["STYLE ID"]}</a> {sku}: ₹{s["MRP"]:,.0f}, {int(s["STOCK AT MRP"]):,} pcs'
                       + (f" · {n}x in {when:%b}" if n and n > 1 else ""))
    checked_n = sum(r["STYLES"] - r["NOT CHECKED"] for r in rows)
    unchecked = sum(r["NOT CHECKED"] for r in rows)
    out += ["", f"🔎 {checked_n:,} styles checked on myntra.com"]
    if unchecked:
        out.append(f"⚠️ {unchecked} styles not checked (no answer)")
    if flagged:
        out.append("👉 Put the TD on these styles (sheet attached)")
    return "\n".join(out)


def file_name(when: datetime) -> str:
    """ZERO TD 26-10-26 10.00 AM.xlsx (no ":" - Windows does not allow it in a file name)."""
    return f"ZERO TD {when:%d-%m-%y %I.%M %p}.xlsx"


def save_to_drive(path: Path, when: datetime) -> str:
    """The workbook into AGENT WORK/MYNTRA/MYNTRA ZERO TD SHEETS/OCT-26/26-10-26/; the folder's link."""
    from ..core.drive import XLSX, agent_folder
    root = agent_folder(AREA, create=True)
    folder = (root.subfolder(FOLDER, create=True).subfolder(f"{when:%b-%y}".upper(), create=True)
              .subfolder(f"{when:%d-%m-%y}", create=True))
    folder.put(path, XLSX)
    return f"https://drive.google.com/drive/folders/{folder.folder_id}"


def source_sheet(dest: Path) -> Path:
    """MYNTRA ZERO TD UPDATE SHEET.xlsx from AGENT WORK/MYNTRA/MYNTRA ZERO TD SHEETS (else AGENT WORK/MYNTRA)."""
    from ..core.drive import agent_folder
    root = agent_folder(AREA, create=True)
    for folder in (root.subfolder(FOLDER), root):
        got = folder.download(SOURCE, dest / SOURCE) if folder else None
        if got:
            return got
    raise RuntimeError(f"{SOURCE} not found in AGENT WORK/MYNTRA/{FOLDER} (nor AGENT WORK/MYNTRA) on Drive")


def update_master(checked: dict[str, pl.DataFrame], when: datetime, work: Path, upload: bool, rebuild: bool):
    """MYNTRA ZERO TD SUMMARY SHEET.xlsx with this check added: (local path, Drive folder link or None, this month's times)."""
    from ..core.drive import XLSX, agent_folder
    from . import history
    folder = agent_folder(AREA, create=True).subfolder(FOLDER, create=True)
    path = None if rebuild else (folder.download(history.NAME, work / "old" / history.NAME)
                                 or folder.download(history.OLD_NAME, work / "old" / history.NAME))
    old = history.read(path)
    if path is None:
        log.info("%s: built from every saved check", history.NAME)
        old = history.from_saved_runs(folder, work / "saved", sorted(set(ACCOUNTS) | set(checked)), FLAGGED)
    rows, runs = history.merge(old, history.run_rows(checked, when, FLAGGED))
    out = history.write(output_dir("myntra-zero-td") / history.NAME, rows, runs)
    link = None
    if upload:
        folder.put(out, XLSX)
        link = f"https://drive.google.com/drive/folders/{folder.folder_id}"
    log.info("%s: %d times at MRP over %d checks", history.NAME, rows.height, runs.height)
    return out, link, history.this_month(rows, when)


def trimmed(answer: dict | str) -> dict | str:
    """Rust shadow (rust/docs/myntra.md): a buyer-side answer cut down to what check() reads."""
    if not isinstance(answer, dict):
        return answer
    keep = ("availableCount", "mrp", "discountedPrice")
    return {"id": answer.get("id"), "mrp": answer.get("mrp"),
            "sellers": [{k: s.get(k) for k in ("displayName", "sellerName")} for s in answer.get("sellers") or []],
            "sizes": [{"label": z.get("label"), "available": z.get("available"),
                       "sizeSellerData": [{k: d.get(k) for k in keep} for d in z.get("sizeSellerData") or []]}
                      for z in answer.get("sizes") or []]}


def run(args) -> int:
    with myntra_shadow.recording(BOT) as rec:
        return _run(args, rec)


def _run(args, rec) -> int:
    import tempfile
    from collections import Counter
    accounts = [a.upper() for a in (csv_list("MYNTRA_ZERO_TD_ACCOUNTS") or ACCOUNTS)]
    work = Path(tempfile.mkdtemp(prefix="zero_td_"))
    sheets = read_source(Path(args.source) if args.source else source_sheet(work), accounts)
    rec.put("accounts", accounts)
    rec.put("sheets", [[a, df] for a, df in sheets.items()])
    notes, master = [], None
    try:
        from ..core import master_sheet as ms
        master = master_styles(ms.download(work), accounts)
        sheets = with_master(sheets, master)
    except Exception as exc:  # noqa: BLE001 - the sheet's own values still give the check
        log.exception("MasterSheet not read: BRAND / SKU from the zero TD sheet only")
        notes.append(f"⚠️ MasterSheet not read, brand / SKU from the zero TD sheet: {telegram.esc(str(exc)[:120])}")
    if not sheets:
        raise RuntimeError(f"No style to check: {SOURCE} has no tab of {', '.join(accounts)}")
    rec.put("master", [[a, df] for a, df in master.items()] if master is not None else None)
    sheets = merge_accounts(sheets, accounts)
    if args.limit:
        sheets = {a: df.head(args.limit) for a, df in sheets.items()}
    rec.put("limit", args.limit)
    rec.put("merged", [[a, df] for a, df in sheets.items()])
    price = None
    try:
        got = Path(args.price_sheet) if args.price_sheet else price_sheet(work)
        price = read_price_sheet(got) if got else None
        if price is None:
            notes.append(f"⚠️ {PRICE_SHEET} not found: ASP of the zero TD styles only")
        elif args.limit:
            price = price.head(args.limit)
    except Exception as exc:  # noqa: BLE001 - zero TD and the zero TD styles' ASP still go out
        log.exception("%s not read", PRICE_SHEET)
        notes.append(f"⚠️ {PRICE_SHEET} not read, ASP of the zero TD styles only: {telegram.esc(str(exc)[:120])}")

    zero_ids = {i for df in sheets.values() for i in df["STYLE ID"].to_list()}
    extra = set(price["STYLE ID"].to_list()) - zero_ids if price is not None else set()
    if price is not None:
        log.info("%s: %d styles, %d already on the zero TD sheet (checked once), %d more", PRICE_SHEET,
                 price.height, price.height - len(extra), len(extra))
    ids = sorted(zero_ids | extra)
    log.info("Looking up %d styles on www.myntra.com", len(ids))
    answers = lookup(ids)
    rec.put("price", price)
    rec.put("answers", [[i, trimmed(a)] for i, a in answers.items()])
    found = {i: check(a) for i, a in answers.items()}
    unchecked = sum(1 for c in found.values() if c["STATUS"] == "NOT CHECKED")
    if unchecked == len(ids):
        errors = Counter(c["ERROR"] for c in found.values()).most_common(3)
        raise RuntimeError("www.myntra.com answered no style: " + "; ".join(f"{e} x{n}" for e, n in errors))

    checked = with_checks(sheets, found)
    when = datetime.now()
    asp = asp_table(checked, price, found, master)
    path = write_workbook(output_dir("myntra-zero-td") / file_name(when), checked, when, asp)
    times, master_path = None, None
    try:
        master_path, link, times = update_master(checked, when, work, not args.no_upload and not args.limit,
                                                 args.rebuild_master)
        if link:
            notes.append(f'📒 <a href="{link}">MYNTRA ZERO TD SUMMARY SHEET</a>: times at MRP per style, day and month')
    except Exception as exc:  # noqa: BLE001 - the check itself still goes out
        log.exception("MYNTRA ZERO TD SUMMARY SHEET not updated")
        notes.append(f"⚠️ MYNTRA ZERO TD SUMMARY SHEET not updated: {telegram.esc(str(exc)[:150])}")
    msg = message(checked, when, times)
    rec.put("when", when)
    rec.put("checked", [[a, df] for a, df in checked.items()])
    rec.put("asp", asp)
    rec.put("asp_range", [num("MYNTRA_ASP_LOW", 999), num("MYNTRA_ASP_HIGH", 1100)])
    rec.put("times", [[i, n] for i, n in (times or {}).items()] if times is not None else None)
    rec.put("text", msg)
    if args.no_upload:
        log.info("Not saved to Drive (test run): %s", path)
    else:
        try:
            month = f"{when:%b-%y}".upper()
            msg += f'\n📁 <a href="{save_to_drive(path, when)}">{FOLDER} / {month} / {when:%d-%m-%y}</a>'
        except Exception as exc:  # noqa: BLE001 - the message and the sheet still go out on Telegram
            log.exception("%s not saved to Drive", path.name)
            msg += f"\n⚠️ Not saved to Drive: {telegram.esc(str(exc)[:150])}"
    if notes:
        msg += "\n" + "\n".join(notes)
    if args.no_telegram:
        print(msg, f"\n{path}", f"\n{master_path}", sep="")
    else:
        telegram.send(msg)
        telegram.send_document(path, f"🏷 Myntra zero TD · {when:%d %b, %I:%M %p}")
    try:
        if asp_due(when, args.asp or args.no_upload):
            send_asp(asp, when, args)
    except Exception as exc:  # noqa: BLE001 - the zero TD check already went out
        log.exception("ASP workbook not sent")
        if not args.no_telegram:
            telegram.send(f"⚠️ Myntra ASP sheet not sent: {telegram.esc(str(exc)[:150])}")
    if unchecked > MAX_UNCHECKED * len(ids):
        log.error("%d of %d styles not checked", unchecked, len(ids))
        return 1
    return 0


def send_asp(asp: pl.DataFrame, when: datetime, args) -> None:
    """The daily ASP workbook: saved in the day's folder on Drive and sent on Telegram."""
    path = write_asp_workbook(output_dir("myntra-zero-td") / asp_file_name(when), asp, when)
    msg = asp_message(asp, when)
    myntra_shadow.rec(BOT).put("asp_text", msg)
    if not args.no_upload and not args.limit:
        month = f"{when:%b-%y}".upper()
        msg += f'\n📁 <a href="{save_to_drive(path, when)}">{FOLDER} / {month} / {when:%d-%m-%y}</a>'
    if args.no_telegram:
        print(msg, f"\n{path}", sep="")
    else:
        telegram.send(msg)
        telegram.send_document(path, f"💰 Myntra ASP {when:%d %b}")


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py myntra-zero-td",
                                description="Styles live on www.myntra.com with stock at MRP (no TD), per account")
    p.add_argument("--source", help="a local copy of the zero TD sheet instead of the one on Drive")
    p.add_argument("--rebuild-master", action="store_true",
                   help="build MYNTRA ZERO TD SUMMARY SHEET again from every saved check (not only add this one)")
    p.add_argument("--price-sheet", help="a local copy of PRICE CHECK SHEET.xlsx instead of the one on Drive")
    p.add_argument("--asp", action="store_true", help="send the daily ASP workbook now (else the first run from 10 AM)")
    p.add_argument("--limit", type=int, default=0, help="only the first N styles of each account (a test)")
    p.add_argument("--no-upload", action="store_true", help="keep the workbook in output/, not on Drive")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    return run_bot("Myntra zero TD", p, run, argv)
