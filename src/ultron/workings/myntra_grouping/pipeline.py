"""Myntra colour grouping: the owner's grouping checker (engine.py, unchanged rules) run by the bot.

Inputs:
  Drive AGENT WORK/MYNTRA/LISTING GROUPING/GROUPING SHEET.xlsx  the groups the owner wants (one tab per
        category, column A = MY SKUs, a blank row between groups) - kept by the owner
  .../LISTING GROUPING/portal template.xlsx                     Myntra's grouping upload template
  Myntra partner portal Seller_Listings_Report of every account: the newest of today / yesterday (the
        9 AM reports batch makes it there), else one asked for
  AGENT WORK/MASTER SHEET/MasterSheet.xlsx                     the SKU master (core/master_sheet.py)
  AGENT WORK/PORTAL REPORTS/MYNTRA (ORDER REPORTs)              sales: the last SALE_MONTHS (3) months'
        order lines delivered (C) or on the way (SH), per account and style
  www.myntra.com/gateway/v2/product/<style>                     each style's live colour group: the
        engine's spider on the office PC, else (refused, or the PC off: MYNTRA_GROUPING_VIA=phone)
        the ULTRON app's Agent mode, which asks the same website API from a mobile line

Output (Drive AGENT WORK/MYNTRA/LISTING GROUPING):
  MYNTRA GROUPING MASTER.xlsx       one sheet per account (every group, style and remark: DONE, NOT DONE,
                                    DONE - EXTRA IN PORTAL, ...; a style in no group is NOT DONE too), on a NOT DONE
                                    style its newest job and reason + Summary; replaced each run
  GROUPING REASONS.xlsx             every row of every job's result report, what the portal said per style
  MYNTRA GROUPING MASTER BRAND WISE.xlsx  the master brand-wise: a sheet per brand with every account's rows
                                    (ACCOUNT first), Summary per brand and account, SUBMISSIONS; replaced each run
  HISTORY/GROUPING_ACCOUNT_WISE_<date>.xlsx   the day's check with all its columns (MISSING IN PORTAL, PORTAL GROUP ...)
  TEMPLATES/<date>/ACC-<seller id>/<unique id>_<brand>_<article>.xlsx   one upload file per pending
                                    group (Unique ID, Group Type, Style ID), ready to submit on Myntra
Telegram: per account the groups, done and pending, and the template files made.

--status: only the portal's upload jobs are read again (8 PM daily, Myntra approves during the day): GROUPING
SUBMISSIONS.xlsx, GROUPING REASONS.xlsx and the job columns of the master. myntra.com is not asked, so GROUPING REMARK stays as of the
last full run. --only-changes: nothing written or sent unless a job changed.
"""
from __future__ import annotations

from ..portals.myntra import ACCOUNTS as MYNTRA_ACCOUNTS  # the one account list
import argparse
import logging
import shutil
import tempfile
from collections import Counter
from datetime import date, datetime, timedelta
from pathlib import Path

import polars as pl

from ..core import portal_reports as pr
from ..core import telegram
from ..core.app import run_bot
from ..core.config import env, num
from ..core.drive import DriveFolder, agent_folder
from ..core import clients
from ..core.myntra_listings import listings_report
from ..core.tables import clean_id, read_text_csv

log = logging.getLogger("bindal.myntra_grouping")

BOT = "myntra-grouping"
FOLDER = ("MYNTRA", "LISTING GROUPING")
SELLER_OF = {acc: str(pid) for acc, pid in MYNTRA_ACCOUNTS.items()}
ACCOUNT_OF = {v: k for k, v in SELLER_OF.items()}
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"


def agent_work() -> DriveFolder:
    return agent_folder()


def subfolder(root: DriveFolder, names, create: bool = False) -> DriveFolder | None:
    f = root
    for n in names:
        f = f.subfolder(n, create=create)
        if f is None:
            return None
    return f


def latest_listings(dest: Path) -> dict[str, Path]:
    """Each account's newest Seller_Listings_Report from the partner portal (since 16 Nov 2026 the
    9 AM reports batch makes it there and no longer saves it to Drive): one of the last
    MYNTRA_GROUPING_LISTINGS_DAYS (1 = today or yesterday) is read; none there: that account is named, nothing is
    asked for (owner, 14 Dec 2026)."""
    from ..portals import myntra as mp
    since = date.today() - timedelta(days=int(num("MYNTRA_GROUPING_LISTINGS_DAYS", 1)))
    found: dict[str, Path] = {}
    errors = []
    for account, seller in SELLER_OF.items():
        try:
            made, data = listings_report(account, since)
            # engine.py reads *Seller_Listings_Report_<seller id>.csv
            path = dest / f"{made}_Seller_Listings_Report_{seller}.csv"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
            found[account] = path
        except Exception as exc:  # noqa: BLE001 - the other accounts are still checked
            if isinstance(exc, mp.SessionExpired):
                raise
            log.warning("%s listings report not got: %s", account, exc)
            errors.append(f"{account}: {str(exc)[:100]}")
    if not found:
        raise RuntimeError("no Myntra listings report got: " + "; ".join(errors))
    return found


def sales_counts(sku_to_style: dict, dest: Path, months: int, accounts: list[str]) -> tuple[dict[tuple[str, str], int], list[str]]:
    """({(seller id, style id): order lines delivered or on the way}, what is missing) over the last
    months' order reports in PORTAL REPORTS (in place of the hand-run tool's sales export). Missing
    names each month an account has no order lines for, since its SALE is low then."""
    counts: dict[tuple[str, str], int] = {}
    missing = []
    month = date.today().replace(day=1)
    for _ in range(months):
        month = (month - timedelta(days=1)).replace(day=1)
        seen = set()
        for f in pr.load("MYNTRA", month, "sale", dest / f"orders_{month:%Y%m}"):
            df = read_text_csv(f, na_words=True)
            df = df.select(*[(pl.col(c) if c in df.columns else pl.lit(None, dtype=pl.Utf8)).alias(c)
                             for c in ("seller id", "style id", "order status", "order line id")])
            seen.update(clean_id(s) for s in df["seller id"].drop_nulls().unique().to_list())
            df = (df.filter(pl.col("order status").is_in(["C", "SH"]).fill_null(False))
                    .unique("order line id", keep="first", maintain_order=True)
                    .filter(pl.col("seller id").is_not_null() & pl.col("style id").is_not_null()))
            for seller, style, n in df.group_by("seller id", "style id").len().iter_rows():
                key = (clean_id(seller), clean_id(style))
                counts[key] = counts.get(key, 0) + int(n)
        lacking = [ACCOUNT_OF.get(a, a) for a in accounts if a not in seen]
        if lacking:
            missing.append(f"{month:%b-%y} ({', '.join(lacking)})")
    return counts, missing


def omsguru_inventory(dest: Path) -> Path | None:
    """OMSGuru's stock of every warehouse, summed per SKU (as the stock-out alert reads it), as the
    inventory file engine.load_inventory takes (SKU, Qty); None when OMSGuru cannot be read."""
    from ..stock.pipeline import stock_of
    try:
        client = clients.omsguru()
        blobs = []
        for wh in list(client.warehouses()) or [None]:
            if wh:
                client.set_warehouse(wh)
            blobs.append(client.export_inventory(wait_minutes=num("STOCK_EXPORT_WAIT_MINUTES", 12)))
    except Exception as exc:  # noqa: BLE001 - the report goes on without INV
        log.warning("OMSGuru inventory not read: %s", exc)
        return None
    stock = stock_of(blobs)
    path = dest / "omsguru_inventory.csv"
    pl.DataFrame({"SKU": list(stock), "Qty": list(stock.values())}).write_csv(path)
    log.info("OMSGuru inventory: %d SKUs, %d units", len(stock), sum(stock.values()))
    return path


def phone_records(style_ids: list[str]) -> dict:
    """The styles' colour groups through the ULTRON app's Agent mode (the Android app on a mobile line asks the same
    www.myntra.com product API as the website), in the engine's cache shape."""
    from ..core import phone
    got = phone.run_job("myntra_style", [int(s) for s in style_ids], wait_minutes=num("GROUPING_PHONE_MINUTES", 40))
    out, old_app = {}, 0
    now = datetime.now().isoformat(timespec="seconds")
    for sid in style_ids:
        a = got.get(str(sid))
        if isinstance(a, dict):
            if "colours" not in a:
                old_app += 1
                continue
            out[sid] = {"http": 200, "fetched": now, "live": True, "color": a.get("baseColour") or "",
                        "colours": [{"styleId": str(c.get("styleId")), "label": c.get("label", "")} for c in a.get("colours") or []]}
        elif a == "NOT FOUND":
            out[sid] = {"http": 404, "fetched": now, "live": False, "colours": []}
    if old_app and not any(r.get("live") for r in out.values()):
        raise RuntimeError("the ULTRON app's Agent mode sends no colour groups yet: update the ULTRON app on the phone")
    return out


def run_status(args) -> int:
    """The upload jobs read again, without the check on myntra.com."""
    from . import submit as sb
    work = Path(tempfile.mkdtemp(prefix="myntra_grouping_"))
    lg = subfolder(agent_work(), FOLDER, create=True)
    old = sb.read_record(lg.download(sb.RECORD, work / "old_record.xlsx"))
    record, problems, _ = sb.sync_jobs(old)
    reasons = sb.read_reasons(lg.download(sb.REASONS, work / "old_reasons.xlsx"))
    record, reasons, more = sb.update_reasons(record, reasons)
    problems += more
    changed = sb.changed_jobs(old, record)
    if args.only_changes and not changed and not problems:
        log.info("No grouping job changed")
        return 0
    master = lg.download("MYNTRA GROUPING MASTER.xlsx", work / "MYNTRA GROUPING MASTER.xlsx")
    if not master:
        raise RuntimeError("MYNTRA GROUPING MASTER.xlsx not found in AGENT WORK/MYNTRA/LISTING GROUPING")
    states = sb.apply(master, record, reasons)
    brand_file = sb.brand_master(master, work / "brand")
    lines = [f"🎨 <b>Myntra grouping status</b> {datetime.now():%Y-%m-%d %H:%M}",
             "<i>the portal's jobs read again; DONE / NOT DONE are as of the last full check</i>", ""]
    lines.append("Changed: " + (" · ".join(f"{s} {n}" for s, n in changed.most_common()) if changed else "no job"))
    lines += [f"<b>{ACCOUNT_OF.get(a, a)}</b> pending groups: {sb.state_line(t)}" for a, t in states.items()]
    lines += [f"❌ {telegram.esc(x)}" for x in problems[:15]]
    if args.no_upload:
        lines.append("\n<i>test run: Drive not changed</i>")
        print("\n".join(lines))
        Path("output/myntra_grouping").mkdir(parents=True, exist_ok=True)
        shutil.copy2(master, Path("output/myntra_grouping") / master.name)
        shutil.copy2(brand_file, Path("output/myntra_grouping") / brand_file.name)
        sb.write_record(record, Path("output/myntra_grouping") / sb.RECORD)
        sb.write_reasons(reasons, Path("output/myntra_grouping") / sb.REASONS)
        return 0
    lg.put(master, XLSX)
    lg.put(brand_file, XLSX)
    lg.put(sb.write_record(record, work / sb.RECORD), XLSX)
    lg.put(sb.write_reasons(reasons, work / sb.REASONS), XLSX)
    text = "\n".join(lines)
    print(text) if args.no_telegram else telegram.send(text)
    return 0


def _record(groups, styles, master, sales, inventory, cache, account_rows) -> None:
    """Rust shadow (rust/docs/myntra.md): the inputs build_account_rows reads (the master, sales and inventory cut
    to the SKUs and styles it can ask for) and the rows and pending groups Python made of them."""
    from ..core import myntra_shadow
    from . import engine as e
    with myntra_shadow.recording(BOT) as rec:
        if not rec.on:
            return
        sids = set(styles["style_id"].to_list()) | set(cache)
        sids |= {c["styleId"] for r in cache.values() for c in r.get("colours", [])}
        skus = {sku for _, g in groups for sku in g} | {r["SKU"] for rows in account_rows.values() for r in rows}
        skus |= {master["style"][s] for s in sids if s in master["style"]}
        finals = {master["final"].get(k, k) for k in skus}
        rec.put("groups", [[c, g] for c, g in groups])
        rec.put("styles", styles.select(e.Style._fields))
        rec.put("final", [[k, master["final"][k]] for k in sorted(skus) if k in master["final"]])
        rec.put("style", [[k, master["style"][k]] for k in sorted(sids) if k in master["style"]])
        rec.put("sales", [[a, sid, n] for (a, sid), n in sales.items() if sid in sids])
        rec.put("inventory", None if inventory is None else [[k, v] for k, v in inventory.items() if k in finals])
        rec.put("cache", [[sid, bool(r.get("live")), r.get("color", ""), [c["styleId"] for c in r.get("colours", [])]]
                          for sid, r in cache.items()])
        rec.put("rows", [[a, [[r.get(c) for c in e.COLUMNS] for r in rows]] for a, rows in account_rows.items()])
        rec.put("pending", [[a, [[uid, g["brand"], g["article"], g["style_ids"]]
                                 for uid, g in e.pending_group_styles(rows).items()]] for a, rows in account_rows.items()])


def run(args) -> int:
    if args.status:
        return run_status(args)
    from . import engine as e
    from . import submit as sb
    work = Path(tempfile.mkdtemp(prefix="myntra_grouping_"))
    for sub in ("input", "sale", "output"):
        (work / sub).mkdir()
    lg = subfolder(agent_work(), FOLDER, create=True)
    if not lg.download("GROUPING SHEET.xlsx", work / "input" / "GROUPING SHEET.xlsx"):
        raise RuntimeError("GROUPING SHEET.xlsx not found in AGENT WORK/MYNTRA/LISTING GROUPING")
    lg.download("portal template.xlsx", work / "portal template.xlsx")
    from ..core import master_sheet as ms
    ms.download(work)                       # AGENT WORK/MASTER SHEET/MasterSheet.xlsx -> work/MasterSheet.xlsx
    listings = latest_listings(work / "input")
    log.info("Listings: %s", {a: p.name for a, p in listings.items()})

    # the engine's folders -> this run's work folder
    e.BASE_DIR, e.INPUT_DIR, e.SALE_DIR, e.OUTPUT_DIR = str(work), str(work / "input"), str(work / "sale"), str(work / "output")
    e.MASTER_FILE, e.GROUPING_FILE = str(work / "MasterSheet.xlsx"), str(work / "input" / "GROUPING SHEET.xlsx")
    e.CACHE_FILE, e.PORTAL_TEMPLATE_FILE = str(work / "output" / "portal_cache.json"), str(work / "portal template.xlsx")
    e.TEMPLATE_DIR = str(work / "output" / "templates")

    groups = e.load_grouping_sheet(e.GROUPING_FILE)
    master = e.load_master(e.MASTER_FILE)
    styles, sku_to_style = e.load_listings(master)
    wanted = {b.strip().lower() for b in e.BRANDS}
    styles = styles.filter(pl.col("brand").str.strip_chars().str.to_lowercase().is_in(sorted(wanted)))
    accounts = sorted(styles["account"].unique().to_list())
    sales, sales_missing = sales_counts(sku_to_style, work / "sale", int(num("GROUPING_SALE_MONTHS", 3)), accounts)
    inv_file = omsguru_inventory(work / "input")
    inventory = e.load_inventory(master) if inv_file else None
    group_skus = {sku for _, skus in groups for sku in skus}
    to_check = sorted(styles.filter(pl.col("my_sku").is_in(sorted(group_skus)))["style_id"].unique().to_list())
    cache: dict = {}
    log.info("%d groups, %d accounts, %d styles to check on myntra.com", len(groups), len(accounts), len(to_check))
    via = (env("MYNTRA_GROUPING_VIA") or "").lower()
    if via != "phone":
        e.fetch_portal(to_check, cache, int(num("GROUPING_CONCURRENCY", 16)))
    missing = [sid for sid in to_check if sid not in cache]
    if to_check and (via == "phone" or len(missing) > len(to_check) * 0.2):
        log.warning("myntra.com answered %d of %d styles here: asking the ULTRON app's Agent mode for the rest",
                    len(to_check) - len(missing), len(to_check))
        cache.update(phone_records(missing))
        missing = [sid for sid in to_check if sid not in cache]
    if to_check and len(missing) > len(to_check) * 0.2:
        raise RuntimeError(f"myntra.com answered for only {len(to_check) - len(missing)} of {len(to_check)} styles: "
                           "report not written (a blocked run would mark live groups as not live)")
    account_rows = {a: e.build_account_rows(a, groups, styles, master, sales, inventory, cache) for a in accounts}
    # no "DONE IN OTHER ACCOUNT" (owner, 6 Nov 2026): a group listed in two accounts is grouped, and
    # its job submitted, in each account on its own
    stamp = f"{datetime.now():%Y-%m-%d}"
    report = work / "output" / f"GROUPING_ACCOUNT_WISE_{stamp}.xlsx"
    for rows in account_rows.values():
        e.pending_group_styles(rows)          # names on the rows the styles an upload cannot move
    _record(groups, styles, master, sales, inventory, cache, account_rows)
    e.write_report(str(report), account_rows)
    e.write_portal_templates(account_rows, stamp)

    # the portal's upload jobs, the pending groups submitted (only --submit), the record into the report
    record = sb.read_record(lg.download(sb.RECORD, work / "old_record.xlsx"))
    record, problems, unread = sb.sync_jobs(record)
    submitted, skipped = 0, {}
    if args.submit and not args.no_upload:
        record, bad, submitted, skipped = sb.submit(Path(e.TEMPLATE_DIR) / stamp, record, args.submit_limit, again=args.again,
                                                    unread=unread)
        problems += bad
        record, more, _ = sb.sync_jobs(record)
        problems += more
    reasons = sb.read_reasons(lg.download(sb.REASONS, work / "old_reasons.xlsx"))
    record, reasons, more = sb.update_reasons(record, reasons)
    problems += more
    master_file = report.with_name("MYNTRA GROUPING MASTER.xlsx")      # HISTORY keeps the check's columns
    shutil.copy2(report, master_file)
    states = sb.apply(master_file, record, reasons)
    brand_file = sb.brand_master(master_file, work / "output")

    lines = [f"🎨 <b>Myntra colour grouping</b> {stamp}", ""]
    for a, rows in account_rows.items():
        rem = Counter(r.get("GROUPING REMARK") for r in rows)
        groups = len({r.get("Unique ID") for r in rows} - {None})
        pending = e.pending_group_styles(rows)
        lines.append(f"<b>{ACCOUNT_OF.get(a, a)}</b>: {groups} groups · DONE {int(rem.get(e.REMARK_DONE, 0))} · "
                     f"NOT DONE {int(rem.get(e.REMARK_NOT_DONE, 0))} · "
                     f"extra in portal {int(rem.get(e.REMARK_EXTRA, 0))} · {len(pending)} groups to submit")
        lines.append(f"   pending groups: {sb.state_line(states.get(a) or sb.Counter())}")
    open_jobs = record.filter(~pl.col("JOB STATUS").fill_null("nan").is_in(sorted(sb.FINISHED))
                              & pl.col("JOB ID").str.contains(r"^\d+$").fill_null(False))
    lines.append(f"\nSubmitted now: <b>{submitted}</b> groups" + "".join(f", {n} skipped ({why})" for why, n in skipped.items())
                 + f" · {len(open_jobs)} jobs waiting on Myntra")
    lines += [f"❌ {telegram.esc(x)}" for x in problems[:15]]
    if inventory is None:
        lines.append("\n<i>INV left blank: OMSGuru's inventory could not be read</i>")
    if missing:
        lines.append(f"\n<i>{len(missing)} styles had no answer from myntra.com: marked {e.REMARK_NO_ANSWER}, not checked</i>")
    if sales_missing:
        lines.append(f"\n<i>SALE is low: no order report for {telegram.esc(', '.join(sales_missing))}</i>")
    if args.no_upload:
        lines.append("\n<i>test run: Drive not changed</i>")
        print("\n".join(lines))
        sb.write_reasons(reasons, work / "output" / sb.REASONS)
        shutil.copytree(work / "output", Path("output") / "myntra_grouping", dirs_exist_ok=True)
        return 0
    lg.put(master_file, XLSX)
    lg.put(brand_file, XLSX)
    lg.subfolder("HISTORY", create=True).put(report, XLSX)
    lg.put(sb.write_record(record, work / sb.RECORD), XLSX)
    lg.put(sb.write_reasons(reasons, work / sb.REASONS), XLSX)
    tdir = Path(e.TEMPLATE_DIR) / stamp
    day = lg.subfolder("TEMPLATES", create=True).subfolder(stamp, create=True)
    n = 0
    for acc_dir in sorted(p for p in tdir.iterdir() if p.is_dir()):
        dest = day.subfolder(acc_dir.name, create=True)
        for f in sorted(acc_dir.glob("*.xlsx")):
            dest.put(f, XLSX)
            n += 1
    lines.append(f"\n<i>Drive AGENT WORK/MYNTRA/LISTING GROUPING: MYNTRA GROUPING MASTER.xlsx, {sb.BRAND_MASTER}, {n} template files in TEMPLATES/{stamp}</i>")
    text = "\n".join(lines)
    print(text) if args.no_telegram else telegram.send(text)
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py myntra-grouping", description=__doc__.splitlines()[0])
    p.add_argument("--no-upload", action="store_true", help="build only (output/myntra_grouping), Drive not changed")
    p.add_argument("--submit", action="store_true", help="submit the pending groups on the Myntra partner portal")
    p.add_argument("--again", action="store_true",
                   help="with --submit: send rejected, failed and recently approved groups too (only a job still waiting holds one back)")
    p.add_argument("--submit-limit", type=int, default=0, help="with --submit: at most that many groups (a test)")
    p.add_argument("--status", action="store_true", help="only read the portal's upload jobs again, myntra.com not asked")
    p.add_argument("--only-changes", action="store_true", help="with --status: nothing written or sent unless a job changed")
    return run_bot("Myntra colour grouping", p, run, argv)
