"""Myntra calculator: the owner's PRICING/MYNTRA CAL V2 tool, run as is for every Myntra account at 2 AM daily
(docs/bots/myntra-calc.md). Owner, 8 Dec 2026: "same to same", no other result; nothing given by hand.

The owner's code (v2/: update_calculator.py, build_gt_report.py, verify_calculator.py, myntra_common.py) runs unchanged
on an account folder laid out as V2's accounts/<seller id>/; this file only fills that folder, the way the owner did by
hand and with his Chrome scanner, and puts the results on Drive:
  config.json                           V2's account config (v2/account_config.json) with the seller id
  input/styles_<seller>.csv             one live style per Brand x Category (portal style list + the calculator's rows)
  input/myntra_commission_<seller>_*.xlsx  the Rate Card Search export of those Brand x Categories (scan.export)
  input/Rate card <name>.pdf            the logistics rate card in force (portal Charges and Policies)
  portal_data/portal_slabs|anchors|check  the owner's scanner, on the bot's portal session (scan.py)
  output/MAIN SELLER ID <seller>.xlsx   the last calculator from Drive (V2's template the first time)
Before V2 runs, its TP TO SP table gets a row for every live style of the account's brands it does not have yet (V2
itself only adds rows to an empty calculator), and TP = COST x 1.22 (the owner's cost sheet, COST_SHEET_ID; else the
MasterSheet's COST), NA without a cost (owner, 8 Dec 2026). SKU = the MasterSheet's MASTER STYLE CODE.
Brands: Fashfun, Murcia, DressBerry, all about you; EXIM every brand.
Every day's TP events, anchors, rate card and PDF also go into the month's rate history (history.py).
An account that fails is named; its Drive files stay as they were.
"""
from __future__ import annotations

import argparse
import io
import json
import logging
import os
import re
import shutil
import subprocess
import sys
from collections import Counter
from datetime import date, timedelta
from pathlib import Path

import polars as pl

from ..core import clients, myntra_shadow, telegram
from ..core.app import run_bot
from ..core.config import output_dir, required
from ..portals.myntra import ACCOUNTS
from ..portals.myntra_pricing import Pricing, Refused
from . import history, scan

log = logging.getLogger("bindal.myntra_calc")

BOT = "myntra-calc"                     # the Rust shadow's name (rust/docs/myntra.md)

FOLDER = ("MYNTRA", "CALCULATOR")       # Drive AGENT WORK/MYNTRA/CALCULATOR: the calculators + GT reports
TEMPLATE = "Myntra Pricing Calculator TEMPLATE.xlsx"    # V2's base template, in FOLDER/TEMPLATE (a new account)
V2 = Path(__file__).with_name("v2")
MARKUP = 1.22                           # TP = COST x 1.22 (owner, 8 Dec 2026; the owner's MAIN TPs are the same)
NA = "NA"                               # TP of a style without a cost
BRANDS = ("Fashfun", "Murcia", "DressBerry", "all about you")    # the owner's brands, 8 Dec 2026 (case does not count)
ALL_BRANDS = ("EXIM",)                  # accounts whose every brand is priced
RETURNS = 0.30                          # Return % of a new row when the calculator has none yet
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"


def num(x) -> float | None:
    try:
        return float(str(x).replace(",", "").strip())
    except (TypeError, ValueError):
        return None


def config(seller: int) -> dict:
    text = (V2 / "account_config.json").read_text(encoding="utf-8").replace("__SELLER_ID__", str(seller))
    return json.loads(text)


def calc_name(seller: int) -> str:
    return config(seller)["calculator_output"].format(seller_id=seller)


def gt_name(seller: int) -> str:
    return config(seller)["gt_report_output"].format(seller_id=seller)


# ---- inputs

def style_list(data: bytes) -> pl.DataFrame:
    """The portal's style list: STYLE ID, BRAND, ARTICLE TYPE, in the portal's order."""
    df = pl.read_csv(io.BytesIO(data), infer_schema=False, encoding="utf8-lossy")
    need = {"STYLE ID", "BRAND NAME", "ARTICLE TYPE"}
    if not need <= set(df.columns):
        raise RuntimeError(f"Myntra style list: columns {sorted(need - set(df.columns))} missing")
    rows = [{"STYLE ID": int(sid), "BRAND": (r["BRAND NAME"] or "").strip(), "ARTICLE TYPE": (r["ARTICLE TYPE"] or "").strip()}
            for r in df.iter_rows(named=True) if (sid := num(r["STYLE ID"]))]
    return pl.DataFrame(rows, schema={"STYLE ID": pl.Int64, "BRAND": pl.Utf8, "ARTICLE TYPE": pl.Utf8}).unique(
        "STYLE ID", keep="first", maintain_order=True)


def costs(dest: Path) -> tuple[dict[str, float] | None, str]:
    """MASTER STYLE CODE -> FINAL COST of the owner's merged cost sheet (AGENT WORK/COST SHEET MERGE WROKING/
    final_single_sheet.xlsx, Drive id COST_SHEET_ID; owner, 8 Dec 2026). (None, why) when it cannot be read: the
    MasterSheet's COST column (filled from the same file at 1 AM) is used then."""
    from ..core.drive import DriveFile
    from ..master_sheet import cost_sheet
    try:
        found, twice = cost_sheet.parse(DriveFile(required("COST_SHEET_ID")).download(dest / "cost.xlsx"))
    except Exception as exc:  # noqa: BLE001 - the MasterSheet's copy of the same costs is the fallback
        log.warning("Cost sheet not read: %s", exc)
        return None, f"cost sheet not read ({str(exc)[:120]}): the MasterSheet's COST used"
    return found, f"{len(found):,} SKUs with a cost" + (f"; {len(twice)} with two costs left out" if twice else "")


def master(dest: Path) -> dict[int, tuple[str, float | None]]:
    """MYNTRA STYLE ID -> (MASTER STYLE CODE, COST) from the SKU master, any Myntra channel."""
    from ..core import master_sheet as ms
    df = ms.load(dest)
    for c in ("Channel Name", "MYNTRA STYLE ID", "MASTER STYLE CODE"):
        if c not in df.columns:
            raise RuntimeError(f"{ms.FILE} has no {c} column")
    df = (df.filter(pl.col("Channel Name").str.to_uppercase().str.strip_chars().str.starts_with("MYNTRA"))
            .with_columns(pl.col("MYNTRA STYLE ID").str.strip_chars().cast(pl.Float64, strict=False).cast(pl.Int64)
                          .alias("_id"),
                          (pl.col("COST") if "COST" in df.columns else pl.lit(None)).cast(pl.Utf8).str.strip_chars()
                          .cast(pl.Float64, strict=False).alias("_cost"))
            .filter(pl.col("_id").is_not_null())
            .sort("_cost", nulls_last=True)
            .group_by("_id", maintain_order=True)
            .agg(pl.col("MASTER STYLE CODE").drop_nulls().first(), pl.col("_cost").drop_nulls().first()))
    return {r["_id"]: (r["MASTER STYLE CODE"] or "", r["_cost"]) for r in df.iter_rows(named=True)}


def table_rows(path: Path) -> list[tuple[int, str, str]]:
    """(style id, brand, category) of the calculator's TP TO SP rows."""
    from python_calamine import CalamineWorkbook
    rows = CalamineWorkbook.from_path(str(path)).get_sheet_by_name("TP TO SP").to_python()
    head = [str(h).strip().lower() for h in rows[0]]
    i, b, c = head.index("style id"), head.index("brand"), head.index("category")
    return [(int(sid), str(r[b]).strip(), str(r[c]).strip()) for r in rows[1:] if (sid := num(r[i]))]


# ---- the calculator's rows (before V2 runs)

KNOWN_CHARGES = {"Collection Cost"}       # a charge per style not in here is named as new on Telegram
SHADOW_COLS = ("style id", "brand", "category", "gender", "sku", "tp", "return %")    # the cells the Rust shadow checks


def own_arrays(ws, first: int, last: int, c1: int, c2: int) -> int:
    """Give every array formula of the table its own cell as range; how many were wrong. Until 22 Dec 2026 a new row
    shared the copied row's formula object, so 1,750 rows of MAIN claimed the range EC2278 and Excel repaired the file."""
    from openpyxl.worksheet.formula import ArrayFormula
    fixed = 0
    for row in ws.iter_rows(min_row=first, max_row=last, min_col=c1, max_col=c2):
        for cell in row:
            v = cell.value
            if isinstance(v, ArrayFormula) and ":" not in v.ref and v.ref != cell.coordinate:
                cell.value = ArrayFormula(cell.coordinate, v.text)      # the text is the cell's own, only the range is wrong
                fixed += 1
    return fixed


def sync_rows(path: Path, live: list[tuple[int, str, str]], genders: dict, tp_of, seen: dict | None = None) -> dict:
    """Add a TP TO SP row for each live (style id, brand, category) the table lacks (formulas and format copied down from
    its last row, as V2's prefill_rows does), and set TP = tp_of(style id, SKU) on every row. Returns counts.
    openpyxl here as in V2 itself (owner, 8 Dec 2026: the V2 tool as is). `seen` (the Rust shadow only) gets the
    SHADOW_COLS cells of the table's header and rows before, and of its rows after."""
    from copy import copy

    import openpyxl
    from openpyxl.formula.translate import Translator
    from openpyxl.worksheet.formula import ArrayFormula
    from openpyxl.utils.cell import column_index_from_string, coordinate_from_string

    wb = openpyxl.load_workbook(path)
    ws = wb["TP TO SP"]
    table = next(iter(ws.tables.values()))
    first, last = table.ref.split(":")
    c1, r1 = coordinate_from_string(first)
    c2, r2 = coordinate_from_string(last)
    ci1, ci2 = column_index_from_string(c1), column_index_from_string(c2)
    col = {str(ws.cell(r1, c).value or "").strip().lower(): c for c in range(ci1, ci2 + 1)}
    for need in ("style id", "brand", "category", "gender", "sku", "tp", "return %"):
        if need not in col:
            raise RuntimeError(f"{path.name}: TP TO SP has no {need!r} column")
    if seen is not None:
        seen["head"] = [ws.cell(r1, col[k]).value for k in SHADOW_COLS]
        seen["before"] = [[ws.cell(r, col[k]).value for k in SHADOW_COLS] for r in range(r1 + 1, r2 + 1)]
    if fixed := own_arrays(ws, r1 + 1, r2, ci1, ci2):
        log.info("%s: %d array formulas pointed at another row, put right", path.name, fixed)
    have, empty, returns = set(), [], Counter()
    for r in range(r1 + 1, r2 + 1):
        sid = num(ws.cell(r, col["style id"]).value)
        if sid:
            have.add(int(sid))
            if (x := num(ws.cell(r, col["return %"]).value)) is not None:
                returns[x] += 1
        else:
            empty.append(r)
    ret = returns.most_common(1)[0][0] if returns else RETURNS
    new = [x for x in live if x[0] not in have]
    src, end = r2, r2
    for sid, brand, category in new:
        if empty:
            r = empty.pop(0)
        else:
            end += 1
            r = end
            for c in range(ci1, ci2 + 1):
                s, d = ws.cell(src, c), ws.cell(r, c)
                v = s.value
                if isinstance(v, str) and v.startswith("="):
                    v = Translator(v, origin=s.coordinate).translate_formula(d.coordinate)
                elif isinstance(v, ArrayFormula):       # its own object and range per row (see own_arrays)
                    v = ArrayFormula(d.coordinate, Translator(v.text, origin=s.coordinate).translate_formula(d.coordinate))
                d.value = v
                if s.has_style:
                    d._style = copy(s._style)
            if ws.row_dimensions[src].height:
                ws.row_dimensions[r].height = ws.row_dimensions[src].height
        for k, v in (("style id", sid), ("brand", brand), ("category", category),
                     ("gender", genders.get((brand, category)) or "Women"), ("sku", None), ("return %", ret)):
            ws.cell(r, col[k], v)
    if end != r2:
        table.ref = f"{c1}{r1}:{c2}{end}"
        if table.autoFilter is not None:
            table.autoFilter.ref = table.ref
    na = rows = 0
    for r in range(r1 + 1, end + 1):
        sid = num(ws.cell(r, col["style id"]).value)
        if not sid:
            continue
        rows += 1
        sku, tp = tp_of(int(sid), ws.cell(r, col["sku"]).value)
        if sku:
            ws.cell(r, col["sku"], sku)
        ws.cell(r, col["tp"], tp)
        na += tp == NA
    if seen is not None:
        seen["after"] = [[ws.cell(r, col[k]).value for k in SHADOW_COLS] for r in range(r1 + 1, end + 1)]
    wb.save(path)
    return {"rows": rows, "new": len(new), "na": na}


# ---- one account

def pick_styles(account: str, portal, rows: list, seen: dict | None = None) -> tuple[list, list[dict]]:
    """(live styles, one style per Brand x Category as the owner's styles file: a live one first, else a calculator row).
    `seen` (the Rust shadow only) gets the portal's style list as read."""
    data = portal.style_list()
    if seen is not None:
        seen["portal"] = data
    every = style_list(data)
    mine = account in ALL_BRANDS
    ours = {b.lower() for b in BRANDS}
    styles = every if mine else every.filter(pl.col("BRAND").str.to_lowercase().is_in(list(ours)))
    live = [(r["STYLE ID"], r["BRAND"], r["ARTICLE TYPE"]) for r in styles.iter_rows(named=True)]
    pick: dict[tuple[str, str], int] = {}
    for sid, b, c in live + [x for x in rows if mine or x[1].lower() in ours]:
        pick.setdefault((b, c), sid)
    return live, [{"brand": b, "category": c, "styleId": sid} for (b, c), sid in sorted(pick.items())]


def tp_lookup(ms_rows: dict, sheet: dict | None):
    """tp_of(style id, SKU) -> (SKU, TP): the MasterSheet's MASTER STYLE CODE (else the row's SKU) and COST x 1.22 from the
    cost sheet (the MasterSheet's COST when the cost sheet was not read), NA without a cost."""
    def tp_of(sid: int, sku):
        code, ms_cost = ms_rows.get(sid, ("", None))
        code = code or (str(sku).strip() if sku else "")
        cost = sheet.get(code) if sheet is not None else ms_cost
        return code, round(cost * MARKUP, 2) if cost else NA
    return tp_of


def _record(account: str, seen: dict, rows: list, live: list, scan_rows: list, genders: dict, counts: dict,
            ms_rows: dict, sheet: dict | None) -> None:
    """One account's inputs and answers for the Rust shadow (MYNTRA_SHADOW=1 only): the portal's style list columns,
    the calculator's rows, the TP TO SP cells before and after sync_rows, the genders and the costs of those styles."""
    r = myntra_shadow.rec(BOT)
    if not r.on:
        return
    try:
        df = pl.read_csv(io.BytesIO(seen["portal"]), infer_schema=False, encoding="utf8-lossy")
        portal = [[x.get(c) for c in ("STYLE ID", "BRAND NAME", "ARTICLE TYPE")] for x in df.iter_rows(named=True)]
        ids = {int(sid) for row in seen["after"] if (sid := num(row[0]))}
        codes = {""} | {ms_rows[i][0] for i in ids if i in ms_rows}
        codes |= {str(row[4]).strip() for row in seen["before"] + seen["after"] if row[4]}
        r.add("accounts", {
            "account": account, "portal": portal, "rows": rows, "live": live,
            # only the picked keys: scan.look_up adds view / status / error / scanId to these dicts in place
            "styles": [{k: x[k] for k in ("brand", "category", "styleId")} for x in scan_rows],
            "genders": [[b, c, g] for (b, c), g in genders.items()], "head": seen["head"], "before": seen["before"], "after": seen["after"],
            "counts": counts, "master": [[i, *ms_rows[i]] for i in sorted(ids) if i in ms_rows],
            "sheet": None if sheet is None else [[c, sheet[c]] for c in sorted(codes) if c in sheet]})
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow bundle %s: %s not recorded (%s)", BOT, account, exc)


def fetch(account: str, root: Path, today: date, shared: dict, keep: dict) -> dict:
    """Fill accounts/<seller>/ for V2 from the portal and Drive; the account's row counts."""
    from ..core.drive import agent_folder
    seller = ACCOUNTS[account]
    home = root / "accounts" / str(seller)
    for sub in ("input", "portal_data", "output"):
        (home / sub).mkdir(parents=True, exist_ok=True)
    (home / "config.json").write_text(json.dumps(config(seller), indent=2), encoding="utf-8")

    folder = agent_folder(*FOLDER)
    calc = home / "output" / calc_name(seller)
    got = folder.cached(calc.name, root.parent / "cache") if folder else None
    if got:
        shutil.copyfile(got, calc)
    else:
        tpl = agent_folder(*FOLDER, "TEMPLATE")
        tpl = tpl.cached(TEMPLATE, root.parent / "cache") if tpl else None
        if not tpl:
            raise RuntimeError(f"no calculator on Drive and no {TEMPLATE} in AGENT WORK/{'/'.join(FOLDER)}/TEMPLATE")
        shutil.copyfile(tpl, calc)
    rows = table_rows(calc)

    portal = clients.myntra(account)
    try:
        pricing = Pricing(portal, seller)
        seen: dict | None = {} if myntra_shadow.rec(BOT).on else None
        live, scan_rows = pick_styles(account, portal, rows, seen)
        try:
            recs, note = pricing.recommendations(), ""
        except Refused as exc:      # FMCC's login, 8 Dec 2026: "PartnerType or userId is null or invalid"
            recs, note = [], f"Pricing > Recommendations refused for this login ({exc}): no incentive anchors / TP events"
            log.warning("%s: %s", account, note)
        lines = ["BRAND NAME,ARTICLE TYPE,STYLE ID"] + [f'"{r["brand"]}","{r["category"]}",{r["styleId"]}' for r in scan_rows]
        (home / "input" / f"styles_{seller}.csv").write_text("\n".join(lines) + "\n", encoding="utf-8")
        others: dict[tuple[str, str], list[int]] = {}
        for sid, b, c in live + rows:
            others.setdefault((b, c), []).append(sid)
        found = scan.portal_data(pricing, str(seller), scan_rows, recs, home / "portal_data", others=others)
        tp_styles = {t["style"] for path in (home / "portal_data").glob("portal_anchors_*.txt") for t in scan.tp_events(path)}
        extra = scan.charges(pricing, rows + live, found["views"], str(seller), home / "portal_data", slabs=found["slabs"],
                             skip_limit=tp_styles)
        terms = scan.export(home / "input" / f"myntra_commission_{seller}_{today}_to_{today}.xlsx", pricing,
                            found["views"], today)
        if "pdf" not in shared:
            name, pdf = pricing.logistics_rate_card(today)
            shared["pdf"] = (re.sub(r'[\\/:*?"<>|]+', " ", name).strip(), pdf)
        name, pdf = shared["pdf"]
        (home / "input" / f"Rate card {name}.pdf").write_bytes(pdf)
    finally:
        clients.myntra_done(portal, account)

    genders = {k: scan.title(v.get("gender")) for k, v in found["views"].items()}
    ms_rows, sheet = keep["master"], keep["cost"][0]
    counts = sync_rows(calc, live, genders, tp_lookup(ms_rows, sheet), seen)
    if seen is not None:
        _record(account, seen, rows, live, scan_rows, genders, counts, ms_rows, sheet)
    return {**counts, "styles": len(live), "keys": len(scan_rows), "terms": terms, "errors": found["errors"], "note": note,
            "charges": extra["found"], "unread": len(extra["unread"])}


def keep_history(months: dict, home: Path, seller: str, today: date) -> None:
    """Today's TP events, anchors, rate card and PDF name of one account into the month's rate history."""
    for path in sorted((home / "portal_data").glob("portal_anchors_*.txt")):
        history.add(months, today, history.from_anchors(seller, path, today))
    for path in sorted((home / "input").glob("myntra_commission_*.xlsx")):
        history.add(months, today, history.from_export(seller, path, today))
    for path in sorted((home / "input").glob("Rate card *.pdf")):
        history.add(months, today, history.from_pdf(path.name[len("Rate card "):], today))


def v2(script: str, home: Path) -> subprocess.CompletedProcess:
    """One of the owner's scripts on the account folder, as run.bat runs it; the day is India's (GitHub's clock is UTC)."""
    env = {**os.environ, "TZ": "Asia/Kolkata", "PYTHONIOENCODING": "utf-8", "PYTHONDONTWRITEBYTECODE": "1"}
    got = subprocess.run([sys.executable, str(V2 / script), str(home)], capture_output=True, text=True, env=env,
                         encoding="utf-8", errors="replace", timeout=1800)
    log.info("%s %s:\n%s%s", script, home.name, got.stdout[-4000:], got.stderr[-4000:])
    return got


def upload(path: Path) -> str:
    from ..core.drive import DriveFile, agent_folder
    return DriveFile(agent_folder(*FOLDER, create=True).put(path, XLSX)).url


def backfill(args) -> int:
    """The rate card (Commission, Fixed Fee, Seller Marketing) and logistics rate card PDF in force on every day from
    --history-from to today, for every account, into the monthly rate history (owner, 8 Dec 2026: "1 Nov se till date
    continue"). The portal answers the rate card for any past day; past TP events and incentive anchors have left
    Pricing > Recommendations, so they are not back-filled. The calculators are not touched."""
    from ..core.drive import agent_folder
    start, today = date.fromisoformat(args.history_from), date.today()
    if start > today:
        raise ValueError(f"--history-from {start} is after today")
    days = [start + timedelta(n) for n in range((today - start).days + 1)]
    out = output_dir("myntra-calc")
    root = out / "backfill"
    shutil.rmtree(root, ignore_errors=True)
    root.mkdir(parents=True)
    accounts = [a.strip().upper() for a in args.accounts.split(",")] if args.accounts else list(ACCOUNTS)
    unknown = [a for a in accounts if a not in ACCOUNTS]
    if unknown:
        raise ValueError(f"unknown Myntra account {', '.join(unknown)} (known: {', '.join(ACCOUNTS)})")
    folder = agent_folder(*FOLDER)
    months: dict = {}
    pdfs: dict[str, bytes] = {}
    pdf_days: set[date] = set()
    failed: list[str] = []
    lines = [f"🧮 <b>Myntra rate history back-fill · {start:%d %b} to {today:%d %b}</b>"]
    for account in accounts:
        seller = ACCOUNTS[account]
        try:
            calc = folder.cached(calc_name(seller), out / "cache") if folder else None
            portal = clients.myntra(account)
            try:
                pricing = Pricing(portal, seller)
                _, scan_rows = pick_styles(account, portal, table_rows(calc) if calc else [])
                errors: list[str] = []
                views = scan.look_up(pricing, scan_rows, errors)
                terms = 0
                for day in days:
                    path = root / f"myntra_commission_{seller}_{day}.xlsx"
                    terms += scan.export(path, pricing, views, day)
                    history.add(months, day, history.from_export(str(seller), path, day))
                    if day not in pdf_days:     # the logistics PDF is the same for every account: once a day
                        name, pdf = pricing.logistics_rate_card(day)
                        pdf_days.add(day)
                        name = re.sub(r'[\\/:*?"<>|]+', " ", name).strip() + ".pdf"
                        pdfs.setdefault(name, pdf)
                        history.add(months, day, history.from_pdf(name, day))
            finally:
                clients.myntra_done(portal, account)
            lines.append(f"{account}: {len(views)} Brand-Categories x {len(days)} days, {terms:,} terms")
            if errors:
                lines.append("  Not found: " + telegram.esc("; ".join(errors))[:400])
        except Exception as exc:  # noqa: BLE001 - one account's failure leaves the others, named
            log.exception("%s failed", account)
            failed.append(account)
            lines.append(f"❌ {account}: {telegram.esc(str(exc)[:300])} (not in the history)")
    if months:
        try:
            links = history.save(months, out, pdfs, not args.no_upload)
            lines += [f'Rate history: <a href="{u}">{n}</a>' if not args.no_upload else f"Rate history: {n}"
                      for n, u in zip(months, links)]
        except Exception as exc:  # noqa: BLE001
            log.exception("rate history not saved")
            failed.append("history")
            lines.append(f"❌ Rate history not saved: {telegram.esc(str(exc)[:300])}")
    lines.append("TP events and incentive anchors of past days are not on the portal any more: not back-filled.")
    text = "\n".join(lines)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
    return 1 if failed else 0


def run(args) -> int:
    if args.history_from:
        return backfill(args)
    with myntra_shadow.recording(BOT):
        return _run(args)


def _run(args) -> int:
    today = date.today()
    out = output_dir("myntra-calc")
    root = out / "work"
    shutil.rmtree(root, ignore_errors=True)
    accounts = [a.strip().upper() for a in args.accounts.split(",")] if args.accounts else list(ACCOUNTS)
    unknown = [a for a in accounts if a not in ACCOUNTS]
    if unknown:
        raise ValueError(f"unknown Myntra account {', '.join(unknown)} (known: {', '.join(ACCOUNTS)})")
    keep = {"master": master(out / "cache"), "cost": costs(out / "cache")}
    lines, failed, shared, got, months = [f"🧮 <b>Myntra calculator · {today:%d %b}</b>"], [], {}, {}, {}
    # every account's portal data first: V2 reads the other accounts' rate card exports too (royalty brands)
    for account in accounts:
        try:
            got[account] = fetch(account, root, today, shared, keep)
            keep_history(months, root / "accounts" / str(ACCOUNTS[account]), str(ACCOUNTS[account]), today)
        except Exception as exc:  # noqa: BLE001 - one account's failure leaves the others
            log.exception("%s failed", account)
            failed.append(account)
            lines.append(f"❌ {account}: {telegram.esc(str(exc)[:300])} (its Drive files are unchanged)")
    for account, st in got.items():
        seller = ACCOUNTS[account]
        home = root / "accounts" / str(seller)
        try:
            for script in ("update_calculator.py", "build_gt_report.py"):
                res = v2(script, home)
                if res.returncode:
                    raise RuntimeError(f"{script}: {((res.stderr or res.stdout).strip().splitlines() or ['failed'])[-1][:300]}")
            check = v2("verify_calculator.py", home)
            verdict = (check.stdout.strip().splitlines() or ["-"])[-1][:200]
            files = [home / "output" / calc_name(seller), home / "output" / gt_name(seller)]
            for f in files:
                shutil.copyfile(f, out / f.name)
            links = [] if args.no_upload else [upload(f) for f in files]
            name = f'<a href="{links[0]}">{account}</a>' if links else account
            gt = f' · <a href="{links[1]}">GT report</a>' if links else ""
            lines.append(f"{name}{gt}: {st['rows']:,} styles ({st['new']:,} new), {st['keys']} Brand-Categories, "
                         f"TP NA (no cost) {st['na']:,}")
            lines.append(f"  Portal check: {telegram.esc(verdict)}" + ("" if check.returncode == 0 else " ⚠️"))
            if st["note"]:
                lines.append(f"  ⚠️ {telegram.esc(st['note'])}")
            if st["charges"]:
                lines.append("  Charges per style: " + ", ".join(
                    f"{'' if n in KNOWN_CHARGES else '🆕 '}{telegram.esc(n)} {c:,} styles" for n, c in sorted(st["charges"].items())))
            if new := sorted(set(st["charges"]) - KNOWN_CHARGES):
                lines.append(f"  🆕 New Myntra charge, own column added and priced in: {telegram.esc(', '.join(new))}")
            if st["unread"]:
                lines.append(f"  ⚠️ Charges not read for {st['unread']:,} styles (NOT READ in the calculator)")
            if st["errors"]:
                lines.append("  Scan errors: " + telegram.esc("; ".join(st["errors"])[:400]))
        except Exception as exc:  # noqa: BLE001
            log.exception("%s failed", account)
            failed.append(account)
            lines.append(f"❌ {account}: {telegram.esc(str(exc)[:300])} (its Drive files are unchanged)")
    if months:
        try:
            pdfs = {f"{shared['pdf'][0]}.pdf": shared["pdf"][1]} if "pdf" in shared else {}
            links = history.save(months, out, pdfs, not args.no_upload)
            name = history.file_name(today)
            lines.append(f'Rate history: <a href="{links[0]}">{name}</a>' if not args.no_upload else f"Rate history: {name}")
        except Exception as exc:  # noqa: BLE001 - named; the calculators are already up
            log.exception("rate history not saved")
            failed.append("history")
            lines.append(f"❌ Rate history not saved: {telegram.esc(str(exc)[:300])}")
    lines.append(f"COST: {telegram.esc(keep['cost'][1])}")
    text = "\n".join(lines)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
    return 1 if failed else 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py myntra-calc", description="Myntra TP / SP calculator per account (2 AM daily)")
    p.add_argument("--accounts", default="", help="e.g. MAIN,DBCC (default: every Myntra account)")
    p.add_argument("--no-upload", action="store_true", help="keep the workbooks in output/, do not put them on Drive")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    p.add_argument("--history-from", default="", help="YYYY-MM-DD: only back-fill the rate history (rate card + PDF) "
                   "from that day to today; the calculators are not run")
    return run_bot("Myntra calculator", p, run, argv)
