"""Daily AJIO SPF run.

  fetch     AJIO returns report + SPF tickets, ERP GRN and dispatch, SRM ledger,
            manual register (Drive), returns POD register (RETURN PODS MASTER)
  build     the user's master script (master_engine.py) on those inputs, then
            OMSGuru order lookups for the returns still open, and a rebuild
  raise     SPF tickets for returns that crossed a claim threshold (claims.py); on the
            days between the Wed + Sat runs (--disputes) only the delivery disputes, so
            each is raised on day 6, inside AJIO's 7-day TAT
  follow    reply on / re-open tickets where AJIO answered (followup.py)
  publish   master back to Drive, action list + summary to Telegram

Transit tickets and replies go only on Wednesday and Saturday (India time, AGENTS.md): a full run on any other day
(/ajiospf, a manual dispatch, the agent's action) is run as --disputes (run_mode).

SPF_DRY_RUN=1 (the default) does everything except posting to AJIO: the planned
tickets and drafted replies are sent to Telegram for review instead. Only an
explicit 0 / false / no / off turns posting on.
"""
from __future__ import annotations

import argparse
import contextlib
import importlib
import io
import logging
import os
import shutil
import sys
import time
import traceback
from datetime import date, datetime, timedelta, timezone
from pathlib import Path

from ..core import dashboard, rust_shadow, telegram
from ..core.app import run_bot
from ..core.config import env, flag, num, output_dir, required
from . import claims, followup, inputs, master_engine
from .inputs import OMS_COLUMNS, write_xlsx
from ..core import clients

IST = timezone(timedelta(hours=5, minutes=30))
FULL_DAYS = (2, 5)          # date.weekday(): Wednesday, Saturday - the only days for transit tickets and replies


def run_mode(master_only: bool, disputes: bool, now: datetime | None = None) -> str:
    """"master" (nothing posted), "disputes" (only the delivery disputes due: AJIO's 7-day TAT cannot wait for the
    next Wed / Sat) or "full" (every ticket and the replies). A full run is only "full" on a Wednesday or Saturday in
    India; on any other day it is "disputes", whoever started it."""
    if master_only:
        return "master"
    now = now.astimezone(IST) if now else datetime.now(IST)
    return "full" if not disputes and now.weekday() in FULL_DAYS else "disputes"


OUTPUT = output_dir("ajio_spf")
WORK = OUTPUT / "work"
MASTER_NAME = "AJIO MASTER.xlsx"
DATA_NAME = master_engine.SOURCE_DATA.name    # INPUT LOG + SPF BOT LOG, next to the master (9 Dec 2026)
# RETURN PODS MASTER (Drive AGENT WORK/RETURN PODS), filled by the phone app's Apps Script
POD_TAB = "PODS"
ENGINE = __package__ + ".master_engine"
log = logging.getLogger("bindal.ajio_spf")


def dry_run(cli_value: str | None) -> bool:
    """True unless posting is switched on explicitly (--dry-run 0 or SPF_DRY_RUN=0/false/no/off)."""
    if cli_value is not None:
        return cli_value != "0"
    return flag("SPF_DRY_RUN", default=True)


# ------------------------------------------------------------------ fetch

def input_log_spans(work: Path | None = None) -> list[tuple[date, date]] | None:
    """The master's INPUT LOG coverage (first, last day of each input), sorted; None when the log is not readable."""
    try:
        from openpyxl import load_workbook
        work = work or WORK
        wb = load_workbook(master_engine.data_book(master_engine.INPUT_LOG_SHEET, work / DATA_NAME,
                                                   work / MASTER_NAME), read_only=True)
        spans = sorted((claims.as_date(r[4]), claims.as_date(r[5]))
                       for r in list(wb["INPUT LOG"].iter_rows(values_only=True))[1:]
                       if r and claims.as_date(r[4]) and claims.as_date(r[5]))
        wb.close()
    except Exception as exc:  # noqa: BLE001 - no log yet: the caller falls back to the refresh window
        log.warning("INPUT LOG not readable (%s)", exc)
        return None
    return spans


def rtv_start(today: date, work: Path | None = None, spans: list[tuple[date, date]] | None = None) -> date:
    """First day the returns report is downloaded from.

    New data starts where the master's INPUT LOG coverage ends, or at its first
    missing day. The last RTV_REFRESH_DAYS (90) are always downloaded again:
    open returns keep changing (delivered date, credit note) and the claim
    rules depend on those fields. spans: the INPUT LOG already read (input_log_spans).
    """
    refresh = today - timedelta(days=num("RTV_REFRESH_DAYS", 90))
    spans = input_log_spans(work) if spans is None else spans
    if not spans:
        log.info("No INPUT LOG coverage; returns report from %s", refresh)
        return refresh
    reach = spans[0][1]
    for start, end in spans[1:]:
        if start > reach + timedelta(days=1):
            break                       # first gap in the coverage
        reach = max(reach, end)
    first_missing = reach + timedelta(days=1)
    log.info("Returns report coverage runs to %s; downloading from %s", reach, min(first_missing, refresh))
    return min(first_missing, refresh)


def open_days(work: Path | None = None) -> list[date] | None:
    """Created days of the master's returns still open (FINAL RETURN STATUS blank on Sheet1 and RETURN IN
    TRANSIT); None when the master is not readable."""
    from openpyxl import load_workbook
    try:
        wb = load_workbook((work or WORK) / MASTER_NAME, read_only=True, data_only=True)
        days = []
        for sheet in master_engine.master_sheets(wb):        # Sheet1 and RETURN IN TRANSIT
            rows = sheet.iter_rows(values_only=True)
            head = [str(h or "").strip() for h in next(rows)]
            created, final = head.index("Return Created Date"), head.index("FINAL RETURN STATUS")
            days += [claims.as_date(r[created]) for r in rows if r and not claims.txt(r[final])]
        wb.close()
    except Exception as exc:  # noqa: BLE001 - the fixed window then
        log.warning("Oldest open return not read: %s", exc)
        return None
    return [d for d in days if d]


def oldest_open(work: Path | None = None) -> date | None:
    """Created day of the master's oldest return still open (FINAL RETURN STATUS blank on Sheet1)."""
    days = open_days(work)
    return min(days) if days else None


def cn_start(today: date, oldest: date | None) -> date:
    """First day of the Credit Note Report (by forward invoice date): from a month before the oldest open return, at
    least CN_DAYS (120), at most CN_MAX_DAYS (400) - fills a blank credit note status."""
    return max(min(today - timedelta(days=num("CN_DAYS", 120)), (oldest or today) - timedelta(days=30)),
               today - timedelta(days=num("CN_MAX_DAYS", 400)))


def report_windows(today: date, work: Path, rec=None) -> tuple[date, date]:
    """(returns report from, credit note report from) as this run works them out from the master: for the 9 AM
    reports batch, which downloads them for this run (`run.py reports`). The master is only read. rec: the
    batch's Rust shadow recorder (rust_shadow), given what the windows were worked out from."""
    from ..core.drive import SPF_CLAIMS, agent_folder, spf_master
    work.mkdir(parents=True, exist_ok=True)
    local = env("SPF_MASTER_XLSX_PATH")
    if local:
        shutil.copy2(local, work / MASTER_NAME)
    else:
        spf_master(MASTER_NAME).download(work / MASTER_NAME)
        folder = agent_folder(SPF_CLAIMS)
        if folder:
            folder.download(DATA_NAME, work / DATA_NAME)
    spans, days = input_log_spans(work), open_days(work)
    if rec is not None:
        rec.put("input_log", spans)
        rec.put("open_days", sorted(days) if days is not None else None)
    return rtv_start(today, work, spans or []), cn_start(today, min(days) if days else None)


def saved_reports(kind: str, first: date, last: date, dest: Path, name) -> None:
    """The 9 AM reports batch's AJIO <kind> files for first..last into dest (named name(a, b)); days it does not
    hold raise (the run names them and posts nothing): nothing is asked of AJIO here (owner, 14 Dec 2026)."""
    from ..core import daily_reports
    got = daily_reports.read("AJIO", kind, first, last, dest / ".batch", wait_minutes=num("REPORTS_WAIT_MINUTES", 30))
    for f in got.files:
        shutil.copy2(f.path, dest / name(max(f.first, first), f.last))
    shutil.rmtree(dest / ".batch", ignore_errors=True)
    if got.missing:
        raise RuntimeError(f"the 9 AM reports batch has no AJIO {kind} report for {daily_reports.missing_text(got.missing)}")


def spf_ticket_details(client, listed: list[dict]) -> tuple[list[dict], str | None]:
    """The details of the SPF tickets listed, and the source error naming those not read (None when all were):
    a ticket left out would make its return look ticket-free, so the run names it and posts nothing."""
    ids = [str(t["ticketId"]) for t in listed if str(t.get("ticketType") or "").strip().upper() == "SPF"]
    details = client.ticket_details(ids)
    read = {str(d.get("ticketId")) for d in details}
    missing = [i for i in ids if i not in read]
    if not missing:
        return details, None
    return details, (f"AJIO tickets: {len(missing)} of {len(ids)} SPF tickets' details not read "
                     f"({', '.join(missing[:10])}{' ...' if len(missing) > 10 else ''})")


def fetch_all(today: date, ctx: dict) -> None:
    """Fill WORK/input with fresh exports. Any failure is recorded in ctx['errors']."""
    from ..portals.erp import Erp
    from ..portals.srm import payment_rows

    inp = WORK / "input"
    lookups = inp / "Manual Sheet"
    lookups.mkdir(parents=True, exist_ok=True)

    def step(name, fn):
        t0 = time.time()
        try:
            fn()
            log.info("%s done in %.0fs", name, time.time() - t0)
        except Exception as exc:  # noqa: BLE001 - one source failing must not stop the others
            log.error("%s failed: %s", name, exc)
            log.debug(traceback.format_exc())
            ctx["errors"].append(f"{name}: {exc}")

    def ajio():
        client = clients.ajio()
        ctx["ajio"] = client
        # the returns and credit note reports: downloaded by the 9 AM reports batch, only read here
        start = rtv_start(today)
        saved_reports("returns", start, today, inp, lambda a, b: f"{a:%Y-%m-%d} to {b:%Y-%m-%d}.xlsx")
        cn_from = cn_start(today, oldest_open())
        saved_reports("credit notes", cn_from, today, inp, lambda a, b: f"CreditNoteReports {a:%Y-%m-%d} to {b:%Y-%m-%d}.xlsx")
        log.info("AJIO: returns report from %s, credit note report from %s (9 AM reports batch)", start, cn_from)
        listed = client.ticket_list(today - timedelta(days=num("TICKET_DAYS", 240)), today)
        details, unread = spf_ticket_details(client, listed)
        if unread:
            ctx["errors"].append(unread)
        ctx["tickets"] = details
        write_xlsx(inp / "Tickets.xlsx", inputs.ticket_sheets(details, client.seller_id))
        log.info("AJIO: %d tickets listed, %d SPF tickets read", len(listed), len(details))

    def erp():
        client = Erp(env("ERP_USERNAME"), env("ERP_PASSWORD"), env("ERP_USER_TOKEN"))
        client.login()
        grn = client.grn()
        write_xlsx(inp / "GR GRN Report.xlsx", {"Sheet": (list(grn[0].keys()) if grn else [], grn)})
        dispatch = [r for r in client.dispatch() if "AJIO" in str(r.get("Order Portal Name") or "").upper()]
        write_xlsx(inp / "Dispatch.xlsx", {"Sheet": (list(dispatch[0].keys()) if dispatch else [], dispatch)})

    def srm():
        client = clients.srm()
        # from the oldest return still open (its G4 / IC can come any day), at least the last
        # SRM_DAYS (365), at most SRM_MAX_DAYS (540)
        start = max(min(today - timedelta(days=num("SRM_DAYS", 365)), oldest_open() or today),
                    today - timedelta(days=num("SRM_MAX_DAYS", 540)))
        log.info("SRM ledger from %s", start)
        items = client.statement(start, today)
        rows = payment_rows(items)
        write_xlsx(inp / "PAYMENT.xlsx", {"data": (list(rows[0].keys()) if rows else [], rows)})

    def pods():
        # the parcels the courier handed over to us (our OTP): received, even before OMS / ERP book them
        import gspread
        from ..core.gauth import credentials
        values = gspread.authorize(credentials(["https://www.googleapis.com/auth/spreadsheets"])).open_by_key(
            required("POD_MASTER_SHEET_ID")).worksheet(POD_TAB).get_all_values()
        head = [h.strip() for h in values[0]] if values else []
        rows = [dict(zip(head, r)) for r in values[1:] if any(c.strip() for c in r)]
        for r in rows:
            r["DATE"] = claims.as_date(r.get("DATE")) or r.get("DATE")
        write_xlsx(inp / "RETURN PODS.xlsx", {POD_TAB: (head, rows)})
        log.info("Return PODs: %d rows", len(rows))

    step("AJIO", ajio)
    step("ERP", erp)
    step("SRM", srm)
    step("Return PODs", pods)


def fetch_drive(ctx: dict) -> None:
    """Master (editable) plus the manual register and old OMS sheet (read only) from Drive."""
    lookups = WORK / "input" / "Manual Sheet"
    local = env("SPF_MASTER_XLSX_PATH")
    if not local:
        from ..core.drive import DriveFile, spf_master
        ctx["master_drive"] = spf_master(MASTER_NAME)      # AGENT WORK/SPF CLAIMS
        ctx["master_drive"].download(WORK / MASTER_NAME, need_edit=True)
        from ..core.drive import SPF_CLAIMS, agent_folder
        ctx["data_folder"] = agent_folder(SPF_CLAIMS)
        if ctx["data_folder"] and not ctx["data_folder"].download(DATA_NAME, WORK / DATA_NAME):
            log.info("%s not on Drive yet: INPUT LOG / SPF BOT LOG read from the master once", DATA_NAME)
        http = ctx["master_drive"].http
        for var, name in (("SPF_MANUAL_DRIVE_FILE_ID", "AJIO RETURN SHEET MANUAL - DRIVE.xlsx"),
                          ("SPF_OMS_DRIVE_FILE_ID", "AJIO RETURN SHEET OMS GURU - DRIVE.xlsx")):
            if env(var):
                try:
                    DriveFile(env(var), http).download(lookups / name)
                except Exception as exc:  # noqa: BLE001
                    ctx["errors"].append(f"Drive {name}: {exc}")
    else:
        shutil.copy2(local, WORK / MASTER_NAME)
        for var, name in (("SPF_MANUAL_XLSX_PATH", "AJIO RETURN SHEET MANUAL - DRIVE.xlsx"),
                          ("SPF_OMS_XLSX_PATH", "AJIO RETURN SHEET OMS GURU - DRIVE.xlsx")):
            if env(var) and Path(env(var)).exists():
                shutil.copy2(env(var), lookups / name)


# ------------------------------------------------------------------ build

# the master build's Rust shadow ("ajio-master", rust/docs/shadows.md): on only when RUST_SHADOW is 1; run() starts it
_MASTER_REC = rust_shadow.Recorder()


def master_shadow_before(rec: rust_shadow.Recorder, work: Path, today: date | None = None) -> dict | None:
    """Before a master build: a copy of the folder it starts from (tmp/ left out) and the day it runs on, for the Rust
    shadow to build again. None when recording is off; never stops the build."""
    if not rec.on:
        return None
    try:
        n = len(rec.data.get("builds", [])) + 1
        base = output_dir(f"shadow/{rec.bot}") / f"build{n}"
        if base.exists():
            shutil.rmtree(base)
        shutil.copytree(work, base / "in", ignore=lambda d, names: ["tmp"] if Path(d) == work else [])
        return {"today": (today or date.today()).isoformat(), "in": str(base / "in"), "base": base,
                "work": str(work.resolve())}
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Master shadow: start not recorded (%s)", exc)
        return None


def master_shadow_after(rec: rust_shadow.Recorder, build: dict | None, work: Path, printed: str,
                        error: str | None) -> None:
    """After a master build: its master, data file, what is left in input/, its printed log and error."""
    if build is None:
        return
    try:
        base = build.pop("base")
        out = base / "out"
        out.mkdir(parents=True, exist_ok=True)
        for key, name in (("master", MASTER_NAME), ("data", master_engine.SOURCE_DATA.name)):
            build[key] = None
            if (work / name).exists():
                shutil.copy2(work / name, out / name)
                build[key] = str(out / name)
        build["left"] = sorted(p.relative_to(work).as_posix() for p in (work / "input").rglob("*") if p.is_file())
        build["log"] = printed
        build["error"] = error
        rec.add("builds", build)
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Master shadow: build not recorded (%s)", exc)


def build_master() -> str:
    """Run the master script inside WORK; returns its printed log."""
    sys.modules.pop(ENGINE, None)
    buf = io.StringIO()
    cwd = os.getcwd()
    shadow = master_shadow_before(_MASTER_REC, WORK)
    error = None
    os.chdir(WORK)
    try:
        engine = importlib.import_module(ENGINE)
        with contextlib.redirect_stdout(buf):
            engine.main()
    except SystemExit as exc:
        error = f"SystemExit: {exc}"
        raise RuntimeError(f"Master build stopped: {exc}\n{buf.getvalue()[-1500:]}") from None
    except Exception as exc:
        error = f"{type(exc).__name__}: {exc}"
        raise
    finally:
        os.chdir(cwd)
        master_shadow_after(_MASTER_REC, shadow, WORK, buf.getvalue(), error)
    (OUTPUT / "master_build.log").write_text(buf.getvalue(), encoding="utf-8")
    return buf.getvalue()


def oms_lookup(today: date, ctx: dict) -> int:
    """Look returns up in OMSGuru and write what it knows into the master.

    Looked up: every return not yet received (last OMS_LOOKUP_DAYS, 180) and
    every row whose FWD AWB is blank (the returns report leaves it out).
    Written back to Sheet1: the forward AWB and carrier where blank (the master
    script then matches the ERP dispatch register on it) and the current
    OMSGuru return status of returns not received. Receipts go to a return
    sheet that the master script reads. Returns how many rows changed.
    """
    from openpyxl import load_workbook
    from ..portals.omsguru_returns import ReturnLookup
    path = WORK / MASTER_NAME
    rows = claims.read_sheet(path)
    oldest = today - timedelta(days=num("OMS_LOOKUP_DAYS", 180))
    wanted, seen = [], set()
    for r in rows:
        created = claims.as_date(r.get("Return Created Date"))
        open_return = (not claims.is_received(r) and not claims.is_cancelled(r)
                       and created is not None and created >= oldest)
        if not open_return and claims.txt(r.get("FWD AWB")):
            continue
        f = claims.row_facts(r)
        key = (f["return_order"], f["sku"])
        if key in seen:
            continue
        seen.add(key)
        wanted.append({"return_order": f["return_order"], "return_awb": f["return_awb"],
                       "forward_awb": f["forward_awb"], "sku": f["sku"], "invoice": f["invoice"],
                       "order_id": claims.txt(r.get("FWD Seller Order ID"))})
    client = ReturnLookup.from_env()
    found, failed = client.lookup_many(wanted)
    record_oms(rust_shadow.rec(), wanted, found, failed)
    if len(failed) > max(5, len(wanted) // 10):
        raise RuntimeError(f"{len(failed)} of {len(wanted)} OMSGuru lookups failed")
    # a few failed: the run goes on, but no ticket on a return OMSGuru may show as received
    ctx["lookup_failed"] = {ret["return_order"] for ret in failed}

    received = [res["received_row"] for _, res in found if res["received_row"]]
    if received:
        write_xlsx(WORK / "input" / "Manual Sheet" / "AJIO RETURN SHEET OMS GURU - LIVE.xlsx",
                   {"Sheet1": (OMS_COLUMNS, received)})
    by_key = {(ret["return_order"], ret["sku"]): res for ret, res in found}
    wb = load_workbook(path)
    awbs = statuses = 0
    for ws in master_engine.master_sheets(wb):          # Sheet1 and RETURN IN TRANSIT
        col = {str(c.value).strip(): c.column - 1 for c in ws[1] if c.value}
        need = ("RETURN ORDER NUMBER", "SELLER SKU", "FWD AWB", "FWD Carrier Name", "OMSGURU STATUS", "MANUAL RETURN STATUS")
        if any(h not in col for h in need):
            raise RuntimeError(f"Master {ws.title} lacks one of {need}")
        for row in ws.iter_rows(min_row=2):
            res = by_key.get((claims.txt(row[col["RETURN ORDER NUMBER"]].value), claims.txt(row[col["SELLER SKU"]].value)))
            if not res:
                continue
            if res["forward_awb"] and not claims.txt(row[col["FWD AWB"]].value):
                row[col["FWD AWB"]].value = res["forward_awb"]
                if res["carrier"] and not claims.txt(row[col["FWD Carrier Name"]].value):
                    row[col["FWD Carrier Name"]].value = res["carrier"]
                awbs += 1
            current = claims.txt(row[col["OMSGURU STATUS"]].value)
            if (res["status"] and not res["received_row"] and "RECEIVED" not in current.upper()
                    and claims.txt(row[col["MANUAL RETURN STATUS"]].value).upper() != "RETURN RECEIVED"
                    and current != res["status"]):
                row[col["OMSGURU STATUS"]].value = res["status"]
                statuses += 1
    master_engine.resave(wb, path)      # keeps the formulas' saved values
    log.info("OMSGuru: %d forward AWBs and %d return statuses written to the master, %d receipts",
             awbs, statuses, len(received))
    ctx.update(oms_checked=len(wanted), oms_found=len(received), fwd_awbs=awbs)
    return awbs + statuses + len(received)


# ------------------------------------------------------------------ raise

# The bot only claims and answers returns whose credit note AJIO has not accepted (claims.cn_accepted):
# every ticket and reply says so.
CN_NOTE = "The credit note for this return has not been accepted."


def describe(cand: claims.Candidate) -> str:
    f = claims.row_facts(cand.first)
    if cand.sub_issue == claims.DISPUTE:
        text = (f"Return {f['return_order']} (AWB {f['return_awb']}, {f['return_carrier']}) is marked delivered "
                f"on {f['marked_delivered_on'] or 'the portal'}, but the shipment has not been received at our "
                f"warehouse - there is no inward / GRN entry for it.")
        if f["ic_reversed"]:
            text += " The invoice payment was later reversed."
        return text + " " + CN_NOTE + " Kindly share the POD or reimburse the invoice amount under SPF."
    return (f"Return {f['return_order']} (AWB {f['return_awb']}, {f['return_carrier']}) was created on "
            f"{f['return_created']} and has still not been received at our warehouse. {CN_NOTE} Kindly check and "
            f"refund the invoice amount under SPF.")


def posted(rec: dict) -> bool:
    """A raise record whose tickets (all, or some of its items') were made on AJIO this run."""
    return str(rec.get("result") or "").startswith("created")


def raise_tickets(cands: list[claims.Candidate], ctx: dict, dry: bool) -> list[dict]:
    """One SPF ticket per item of each candidate return. Each item is checked and raised on its own: an item a ticket
    already claims (ajio.claims_item) is left, one item's failure never stops or hides the others, and every ticket
    made is recorded (rec["ticket"], and per seller SKU in rec["by_sku"] for the master), so the next run claims only
    the items still without one."""
    from ..portals.ajio import AjioUnsure, claims_item, spf_payload
    client = ctx.get("ajio")
    done, cap = [], num("MAX_RAISE_PER_RUN", 40)
    for cand in cands:
        f = claims.row_facts(cand.first)
        rec = {"return_order": cand.return_order, "pob": cand.pob_id, "type": cand.sub_issue,
               "reason": cand.reason, "awb": f["return_awb"], "invoice": f["invoice"],
               "amount": f["invoice_amount"], "sku": ", ".join(claims.txt(r.get("SELLER SKU")) for r in cand.rows),
               "ticket": "", "result": ""}
        if cand.return_order in ctx.get("lookup_failed", ()):
            rec["result"] = "skipped (OMSGuru lookup failed)"
            done.append(rec)
            continue
        if len([d for d in done if posted(d) or d["result"] == "dry-run"]) >= cap:
            rec["result"] = "over daily cap"
            done.append(rec)
            continue
        if dry or client is None:
            rec["result"] = "dry-run" if dry else "skipped (AJIO not logged in)"
            done.append(rec)
            continue
        try:
            existing = client.return_tickets(cand.return_order)
            if any(claims_item([t], {}) for t in existing):        # a ticket naming no item: it may cover them all
                rec.update(result="already has ticket", ticket=", ".join(str(t.get("ticketId")) for t in existing))
                done.append(rec)
                continue
            ro = client.return_order(cand.return_order, cand.pob_id)
            if not ro or not ro.get("returnOrderItems"):
                rec["result"] = "return order not found on portal"
                done.append(rec)
                continue
            sub = claims.DISPUTE if str(ro.get("returnStatus")).upper() == "RETURN_DELIVERED" else cand.sub_issue
            made, have, failed, by_sku = [], [], [], {}
            for item in ro["returnOrderItems"]:
                on = claims_item(existing, item)
                if on:
                    have += on
                    continue
                what = (item.get("product") or {}).get("sellerSkuId") or item.get("returnItemId")
                try:
                    tid = client.create_spf(spf_payload(ro, item, sub, describe(cand), cand.pob_id, env("AJIO_USERNAME")))
                    made.append(tid)
                    by_sku[claims.txt((item.get("product") or {}).get("sellerSkuId"))] = tid
                    time.sleep(1.2)
                except AjioUnsure as exc:   # AJIO may have made it: not sent again, the next run checks the item
                    failed.append(f"{what}: unsure ({exc})")
                except Exception as exc:  # noqa: BLE001 - the next item still goes
                    failed.append(f"{what}: {exc}")
            rec.update(ticket=", ".join(dict.fromkeys(made + have)), type=sub, by_sku=by_sku)
            if made and not failed:
                rec["result"] = "created"
            elif made:
                rec["result"] = f"created {len(made)}, failed {len(failed)}: {'; '.join(failed)}"[:300]
            elif failed:
                rec["result"] = f"error: {'; '.join(failed)}"[:300]
            else:
                rec["result"] = "already has ticket"
        except Exception as exc:  # noqa: BLE001
            rec["result"] = f"error: {exc}"[:300]
        done.append(rec)
    return done


# ------------------------------------------------------------------ follow up

def follow_up(rows: list[dict], ctx: dict, dry: bool, now: datetime) -> list[dict]:
    client, tickets = ctx.get("ajio"), ctx.get("tickets") or []
    if client is None:
        return []
    by_rt, by_line = {}, {}
    for r in rows:
        by_rt.setdefault(claims.txt(r.get("RETURN ORDER NUMBER")), []).append(r)
        by_line[(claims.txt(r.get("FWD B2B INVOICE No")), claims.txt(r.get("SELLER SKU")))] = r
    gemini = followup.Gemini(env("GEMINI_API_KEY")) if env("GEMINI_API_KEY") else None
    cap, cooldown = num("MAX_REPLIES_PER_RUN", 30), num("REPLY_COOLDOWN_HOURS", 24)
    out = []
    for t in tickets:
        if len(out) >= cap:
            break
        od = t.get("orderDetails") or {}
        mine = by_rt.get(str(od.get("returnOrderId") or "")) or [
            by_line.get((str(od.get("forwardInvoiceNumber") or ""), str(od.get("skuId") or "")))]
        mine = [r for r in mine if r]
        # Received, or never picked up from the customer: nothing to chase. Credit note accepted:
        # the team's claim, the bot does not answer it.
        if not mine or any(claims.is_received(r) or claims.not_picked(r) or claims.cn_accepted(r) for r in mine):
            continue
        if not followup.needs_us(t, client.seller_id, now, cooldown):
            continue
        facts = claims.row_facts(mine[0])
        plan = followup.plan_reply(t, facts, client.seller_id, gemini)
        if gemini is not None:
            time.sleep(num("GEMINI_PAUSE_SECONDS", 8))   # free tier: stay under the per-minute limit
        if plan is None:
            continue
        if CN_NOTE.lower() not in plan.reply.lower():
            plan.reply = plan.reply.rstrip() + "\n\n" + CN_NOTE     # credit note not accepted (else no reply)
        rec = {"ticket": plan.ticket_id, "return_order": plan.return_order, "status": plan.status,
               "reopen": "yes" if plan.reopen else "", "why": plan.reason, "by": plan.source,
               "reply": plan.reply, "result": "dry-run"}
        if not dry:
            try:
                client.comment(plan.ticket_id, plan.reply)
                rec["result"] = "sent"
                time.sleep(1.0)
            except Exception as exc:  # noqa: BLE001
                rec["result"] = f"error: {exc}"[:300]
        out.append(rec)
    return out


# ------------------------------------------------------------------ master log

LOG_SHEET = "SPF BOT LOG"
LOG_COLUMNS = ["RUN DATE", "MODE", "ACTION", "RETURN ORDER", "TICKET ID", "TYPE / STATUS", "REASON",
               "AMOUNT", "RESULT", "REPLY TEXT"]


def read_bot_log(path: Path) -> list[list]:
    """The bot's own history sheet: in the data file next to the master (path), else the master itself."""
    from openpyxl import load_workbook
    try:
        found = master_engine.data_book(LOG_SHEET, path.with_name(DATA_NAME), path)
        if found is None:
            return []
        wb = load_workbook(found, read_only=True)
        if LOG_SHEET not in wb.sheetnames:
            return []
        rows = [list(r) for r in list(wb[LOG_SHEET].iter_rows(values_only=True))[1:] if any(r)]
        wb.close()
        return rows
    except Exception as exc:  # noqa: BLE001
        log.warning("Could not read %s: %s", LOG_SHEET, exc)
        return []


def write_bot_log(path: Path, previous: list[list], raised: list[dict], replies: list[dict],
                  dry: bool, today: date) -> None:
    """Append this run to the SPF BOT LOG sheet and, for tickets really created,
    fill TICKET ID / STATUS on their Sheet1 rows at once (the ticket export
    would only bring them in on the next run)."""
    from openpyxl import load_workbook
    from openpyxl.styles import Font, PatternFill
    mode = "DRY RUN" if dry else "LIVE"
    new = [[today, mode, "RAISE", r["return_order"], r["ticket"], r["type"], r["reason"], r["amount"],
            r["result"], ""] for r in raised]
    new += [[today, mode, "REPLY" + (" + RE-OPEN" if r["reopen"] else ""), r["return_order"], r["ticket"],
             r["status"], r["why"], None, r["result"], r["reply"]] for r in replies]
    def log_sheet(data_wb):
        ws = data_wb.create_sheet(LOG_SHEET)
        ws.append(LOG_COLUMNS)
        for cell in ws[1]:
            cell.font, cell.fill = Font(bold=True), PatternFill("solid", fgColor="FFFFFF00")
        for row in new[::-1] + previous:       # newest run on top
            ws.append(row)
        for col, width in zip("ABCDEFGHIJ", (12, 9, 18, 14, 16, 26, 40, 10, 22, 80)):
            ws.column_dimensions[col].width = width
        ws.freeze_panes = "A2"
        for cell in ws["A"][1:]:
            cell.number_format = "dd-mm-yyyy"
    # the log goes to the bot's data file, not the master (owner, 9 Dec 2026)
    master_engine.save_data_sheet(log_sheet, LOG_SHEET, path.with_name(DATA_NAME))

    wb = load_workbook(path)
    if LOG_SHEET in wb.sheetnames:          # the master's old copy, from before 9 Dec 2026
        del wb[LOG_SHEET]
    created = {r["return_order"]: r for r in raised if posted(r)}
    for sheet in (master_engine.master_sheets(wb) if created else []):   # Sheet1 and RETURN IN TRANSIT
        head = {str(c.value).strip(): c.column for c in sheet[1] if c.value}
        rt, tid, st = head.get("RETURN ORDER NUMBER"), head.get("TICKET ID"), head.get("STATUS")
        sku = head.get("SELLER SKU")
        if rt and tid:
            for row in sheet.iter_rows(min_row=2):
                rec = created.get(claims.txt(row[rt - 1].value))
                ticket = rec and ticket_of_row(rec, claims.txt(row[sku - 1].value) if sku else "")
                if ticket:
                    row[tid - 1].value = ticket
                    if st:
                        row[st - 1].value = "CREATED (bot)"
    master_engine.resave(wb, path)      # keeps the formulas' saved values


def ticket_of_row(rec: dict, sku: str) -> str:
    """The ticket id(s) a master row of a return raised this run gets: its own item's ticket; every id of the return
    when all its items were raised (a row whose SKU the portal names differently); none for a row whose item failed,
    so the next run claims it."""
    by_sku = rec.get("by_sku") or {}
    if sku in by_sku:
        return by_sku[sku]
    return rec["ticket"] if rec.get("result") == "created" else ""


# ------------------------------------------------------------------ report

CLOSED_TICKETS = ("RESOLVED", "CLOSED")


def pod_tickets(rows) -> list[tuple[str, str, str]]:
    """(return order, ticket, ticket status) of the returns the courier handed over to us (POD) whose
    claim ticket is still open: the team books the parcel in and has the ticket closed."""
    seen, out = set(), []
    for r in rows:
        rt = claims.txt(r.get("RETURN ORDER NUMBER"))
        status = claims.txt(r.get("STATUS"))
        if (claims.txt(r.get("OMSGURU STATUS")) == master_engine.POD_RECEIVED and claims.has_ticket(r)
                and status.upper() not in CLOSED_TICKETS and rt not in seen):
            seen.add(rt)
            out.append((rt, claims.txt(r.get("TICKET ID")), status))
    return out


def summary(rows, raised, replies, soon, ctx, dry, today) -> str:
    """Short lines for a phone screen."""
    esc = telegram.esc
    pending = sum(1 for r in rows if not claims.is_received(r))
    ok_raise = [r for r in raised if posted(r) or r["result"] == "dry-run"]
    by_type = {}
    for r in ok_raise:
        by_type[r["type"]] = by_type.get(r["type"], 0) + 1
    sent = [r for r in replies if r["result"] in ("sent", "dry-run")]
    kind = {claims.DISPUTE: "Dispute", claims.NOT_DELIVERED: "Not delivered"}
    lines = [f"🧾 <b>AJIO SPF · {today:%d %b %Y}</b>"]
    if ctx.get("disputes_only"):
        lines.append("<i>Master + delivery disputes due (day 6) — replies and transit tickets on Wed + Sat</i>"
                     + (" · 🧪 dry run" if dry else ""))
    elif ctx.get("master_only"):
        lines.append("<i>Master update — tickets and replies run on Wed + Sat</i>")
    elif dry:
        lines.append("🧪 <i>Dry run — nothing posted</i>")
    lines += ["",
              f"📦 Returns {len(rows)}",
              f"✅ Received {len(rows) - pending} · ⏳ Open {pending}",
              f"🎫 Tickets {'to raise' if dry else 'raised'}: <b>{len(ok_raise)}</b>"
              + (" (" + ", ".join(f"{kind.get(k, k.title())} {v}" for k, v in sorted(by_type.items())) + ")"
                 if by_type else ""),
              f"💬 Replies {'drafted' if dry else 'sent'}: <b>{len(sent)}</b>"
              + (f" · re-open {sum(1 for r in sent if r['reopen'])}" if sent else ""),
              f"🔜 Coming: dispute {soon['dispute']} · transit {soon['transit']}"]
    pk = ctx.get("pickup")
    if pk:
        lines += ["", "🚚 <b>Courier pickup</b> (open returns)",
                  f"   picked {pk.get('PICKED UP', 0)} · not picked {pk.get('NOT PICKED UP', 0)}",
                  f"   cancelled {pk.get('PICKUP CANCELLED', 0)} · failed {pk.get('PICKUP FAILED', 0)}",
                  f"   no tracking {pk.get('NO TRACKING', 0)}"]
    elif ctx.get("pickup_error"):
        lines.append(f"🚚 Pickup check failed: {esc(ctx['pickup_error'])[:120]}")
    if soon["missed_dispute"]:
        lines.append(f"⌛ Too old for a ticket (>{num('DISPUTE_MAX_DAYS', 365)} days): {soon['missed_dispute']}")
    pod_open = pod_tickets(rows)
    if pod_open:
        lines += ["", f"📬 <b>Parcel came back (POD), ticket still open</b>: {len(pod_open)}",
                  "<i>book it in OMS / ERP and get the ticket closed - the bot no longer answers it</i>"]
        lines += [f"• {esc(rt)} · {esc(t)} <i>{esc(st)}</i>" for rt, t, st in pod_open[:15]]
        if len(pod_open) > 15:
            lines.append(f"… +{len(pod_open) - 15} more (OMSGURU STATUS = {master_engine.POD_RECEIVED})")
    manual = ctx.get("manual") or []
    if manual:
        lines += ["", f"✋ <b>Claim by hand</b> (credit note accepted, bot leaves these): {len(manual)}"]
        lines += [f"• {esc(c.return_order)} <i>{esc(c.reason)}</i>" for c in manual[:10]]
        if len(manual) > 10:
            lines.append(f"… +{len(manual) - 10} more (CLAIM STATUS = MANUAL CLAIM on the master)")
    other = [r for r in raised if not (posted(r) and r["result"] == "created") and r["result"] != "dry-run"]
    if other:
        lines.append(f"↪️ Skipped / failed: {len(other)}")
    if ok_raise:
        lines.append("")
    for r in ok_raise[:10]:
        lines.append(f"• <b>{esc(r['return_order'])}</b> {kind.get(r['type'], esc(r['type'].title()))} ₹{r['amount']:.0f}")
        lines.append(f"   <i>{esc(r['reason'])}</i>")
    if len(ok_raise) > 10:
        lines.append(f"… +{len(ok_raise) - 10} more in the file")
    if ctx["errors"]:
        lines += ["", "⚠️ <b>Errors</b> (raising and replies paused):"]
        lines += [f"• {esc(e)[:160]}" for e in ctx["errors"]]
    drive = ctx.get("master_drive")
    if drive is not None and getattr(drive, "meta", None):
        lines += ["", f'📄 <a href="{drive.url}">Open AJIO MASTER</a>']
    return "\n".join(lines)


def dashboard_data(rows, raised, replies, soon, ctx, dry, today) -> dict:
    """Open returns by age and value, what this run raised / replied, courier pickup counts."""
    ages = {"0-30": [0, 0.0], "31-60": [0, 0.0], "61-90": [0, 0.0], "90+": [0, 0.0]}
    with_ticket = 0
    for r in rows:
        if claims.is_received(r) or claims.is_cancelled(r):
            continue
        created = claims.as_date(r.get("Return Created Date"))
        if not created:
            continue
        age = (today - created).days
        bucket = "0-30" if age <= 30 else "31-60" if age <= 60 else "61-90" if age <= 90 else "90+"
        ages[bucket][0] += 1
        ages[bucket][1] += claims.amount(r.get("FWD B2B Invoice Amt"))
        with_ticket += claims.has_ticket(r)
    pending = sum(1 for r in rows if not claims.is_received(r))
    return {
        "date": today, "dry": dry, "returns": len(rows), "received": len(rows) - pending, "open": pending,
        "open_by_age": [{"age": k, "count": v[0], "value": round(v[1])} for k, v in ages.items()],
        "open_with_ticket": with_ticket, "soon": soon, "pickup": ctx.get("pickup") or {},
        "raised": [{k: r.get(k) for k in ("return_order", "type", "reason", "amount", "ticket", "result")} for r in raised][:200],
        "replies": [{k: r.get(k) for k in ("ticket", "return_order", "status", "reopen", "why", "result")} for r in replies][:200],
        "errors": ctx["errors"],
    }


def actions_file(raised, replies, today) -> Path:
    path = OUTPUT / f"SPF_ACTIONS_{today:%Y-%m-%d}.xlsx"
    raise_cols = ["return_order", "pob", "type", "reason", "awb", "invoice", "amount", "sku", "ticket", "result"]
    reply_cols = ["ticket", "return_order", "status", "reopen", "why", "by", "reply", "result"]
    return write_xlsx(path, {"Raise": (raise_cols, raised), "Replies": (reply_cols, replies)})


# ------------------------------------------------------------------ Rust shadow

# the master columns the claim rules, the ticket text, the summary and the dashboard read (claims.py, describe,
# pod_tickets, dashboard_data): the Rust shadow (rust/docs/shadows.md) gets only these
SHADOW_COLUMNS = (
    "RETURN ORDER NUMBER", "POB ID", "OMSGURU STATUS", "MANUAL RETURN STATUS", "TICKET ID", "COURIER PICKUP",
    "Credit Note Acceptance date", "Credit Note Posting Status", "Return Delivered Date", "3PL Delivery Status",
    "Return Status", "Delivery Challan Date", "Return Created Date", "G4 PAYMENT", "IC REVERSE", "Return AWB No",
    "Return Carrier Name", "FWD B2B Invoice Amt", "STATUS",
)


def _cands(cands: list[claims.Candidate]) -> list[list]:
    return [[c.return_order, c.pob_id, c.sub_issue, c.reason, c.age, len(c.rows)] for c in cands]


def record_rules(rec: rust_shadow.Recorder, rows: list[dict], today: date, rules: claims.Rules, mode: str,
                 act_dry: bool) -> None:
    """What the claim rules read and made of it (the Rust shadow reruns them). Pure reads; never stops the run."""
    if not rec.on:
        return
    rec.put("columns", list(SHADOW_COLUMNS))
    rec.put("rows", [[r.get(c) for c in SHADOW_COLUMNS] for r in rows])
    rec.put("today", today)
    rec.put("rules", [rules.dispute_after, rules.dispute_max, rules.transit_after, rules.transit_max])
    rec.put("mode", mode)
    rec.put("act_dry", act_dry)
    cands = claims.candidates(rows, today, rules)
    rec.put("candidates", _cands(cands))
    rec.put("descriptions", [describe(c) for c in cands])
    rec.put("manual", _cands(claims.candidates(rows, today, rules, accepted=True)))
    rec.put("soon", claims.upcoming(rows, today, rules))


def record_summary(rec: rust_shadow.Recorder, raised: list[dict], replies: list[dict], ctx: dict, text: str,
                   board: dict) -> None:
    """The portal's answers the summary shows (what was raised / replied), the run's notes, and the summary and
    dashboard Python made of them."""
    if not rec.on:
        return
    rec.put("raised", [{k: r.get(k) for k in ("return_order", "type", "reason", "amount", "result")} for r in raised])
    rec.put("replies", [{k: r.get(k) for k in ("result", "reopen")} for r in replies])
    drive = ctx.get("master_drive")
    rec.put("ctx", {"disputes_only": bool(ctx.get("disputes_only")), "master_only": bool(ctx.get("master_only")),
                    "pickup": ctx.get("pickup") or None, "pickup_error": ctx.get("pickup_error"),
                    "errors": list(ctx["errors"]),
                    "drive_url": drive.url if drive is not None and getattr(drive, "meta", None) else None})
    rec.settings("DISPUTE_MAX_DAYS")
    rec.put("text", text)
    rec.put("dashboard", {k: board[k] for k in ("returns", "received", "open", "open_by_age", "open_with_ticket")})


def record_fetch(rec: rust_shadow.Recorder, ctx: dict) -> None:
    """What the fetch left in input/ (file names), its errors and the SPF tickets read: a Rust rehearsal fetches
    again (reads only) and compares."""
    if not rec.on:
        return
    try:
        inp = WORK / "input"
        rec.put("inputs", sorted(p.relative_to(inp).as_posix() for p in inp.rglob("*") if p.is_file()))
        rec.put("fetch_errors", list(ctx["errors"]))
        rec.put("spf_tickets", sorted(str(t.get("ticketId")) for t in ctx.get("tickets") or []))
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: fetch not recorded (%s)", exc)
        rec.on = False


def record_oms(rec: rust_shadow.Recorder, wanted: list[dict], found: list, failed: list[dict]) -> None:
    """The returns looked up in OMSGuru and its answers: a Rust rehearsal replays them (looking up again would read
    a state this run already changed)."""
    if not rec.on:
        return
    try:
        rec.put("oms", {"wanted": wanted, "found": [[ret, res] for ret, res in found], "failed": failed})
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: OMSGuru lookups not recorded (%s)", exc)
        rec.on = False


def record_final(rec: rust_shadow.Recorder, raised: list[dict], replies: list[dict], ctx: dict) -> None:
    """Every ticket and reply record as made (the rehearsal replays them: raising again would find them raised), the
    errors the posting decision saw, and the master and data file as uploaded (compared cell by cell)."""
    if not rec.on:
        return
    try:
        rec.put("raised_full", raised)
        rec.put("replies_full", replies)
        rec.put("errors_at_rules", list(ctx["errors"]))
        out = output_dir(f"shadow/{rec.bot}") / "final"
        out.mkdir(parents=True, exist_ok=True)
        for name in (MASTER_NAME, DATA_NAME):
            if (WORK / name).exists():
                shutil.copy2(WORK / name, out / name)
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: final files not recorded (%s)", exc)
        rec.on = False


# ------------------------------------------------------------------ main

def run(args) -> int:
    global _MASTER_REC
    rec = rust_shadow.start("ajio-spf")
    _MASTER_REC = rust_shadow.Recorder("ajio-master")
    try:
        return _run(args, rec)
    finally:
        rec.save()
        _MASTER_REC.save()


def _run(args, rec: rust_shadow.Recorder) -> int:
    dry = dry_run(args.dry_run)
    now = datetime.now()
    today = now.date()
    if WORK.exists():
        shutil.rmtree(WORK)
    (WORK / "input" / "Manual Sheet").mkdir(parents=True)
    ctx = {"errors": []}
    raised: list[dict] = []
    replies: list[dict] = []
    try:
        fetch_drive(ctx)
        bot_log = read_bot_log(WORK / MASTER_NAME)
        fetch_all(today, ctx)
        record_fetch(rec, ctx)
        build_master()
        try:
            # Second pass when OMSGuru changed anything: receipts, and forward AWBs
            # the master script matches the ERP dispatch register on.
            if oms_lookup(today, ctx):
                build_master()
        except Exception as exc:  # noqa: BLE001
            log.error("OMSGuru failed: %s", exc)
            ctx["errors"].append(f"OMSGuru: {exc}")
        try:
            from . import pickup
            ctx["pickup"] = pickup.check(WORK / MASTER_NAME)
        except Exception as exc:  # noqa: BLE001 - the master still goes out
            # not only information: claims.not_picked stops a claim on a parcel the courier never picked up
            log.error("Courier pickup check failed: %s", exc)
            ctx["pickup_error"] = str(exc)
            ctx["errors"].append(f"Courier pickup check: {exc}")
        rows = claims.read_sheet(WORK / MASTER_NAME)
        rules = claims.Rules(num("DISPUTE_AFTER_DAYS", claims.DISPUTE_AFTER), num("DISPUTE_MAX_DAYS", 365),
                             num("TRANSIT_AFTER_DAYS", 60), num("TRANSIT_MAX_DAYS", 90))
        # A missing lookup source could make a received parcel look lost, so
        # nothing is posted to AJIO on a run where any source failed.
        act_dry = dry or bool(ctx["errors"])
        mode = run_mode(args.master_only, args.disputes)
        if mode == "disputes" and not args.disputes:
            log.info("Not a Wednesday or Saturday in India: delivery disputes only, no transit tickets or replies")
        ctx["master_only"] = mode == "master"
        ctx["disputes_only"] = mode == "disputes"
        if mode == "master":
            # the master only; tickets and replies stay on their own days
            raised, replies = [], []
        elif mode == "disputes":
            # the 9 AM run between Wed and Sat: a delivery dispute must reach AJIO within 7 days of
            # the delivery, so the ones due (day 6) are raised every day; no replies, no transit tickets
            due = [c for c in claims.candidates(rows, today, rules) if c.sub_issue == claims.DISPUTE]
            raised = raise_tickets(due, ctx, act_dry)
        else:
            raised = raise_tickets(claims.candidates(rows, today, rules), ctx, act_dry)
            replies = follow_up(rows, ctx, act_dry, now)
        soon = claims.upcoming(rows, today, rules)
        ctx["manual"] = claims.candidates(rows, today, rules, accepted=True)
        try:
            record_rules(rec, rows, today, rules, mode, act_dry)
        except Exception as exc:  # noqa: BLE001 - recording never stops the run
            log.warning("Shadow: rules not recorded (%s)", exc)
            rec.on = False
        write_bot_log(WORK / MASTER_NAME, bot_log, raised, replies, act_dry, today)
        record_final(rec, raised, replies, ctx)
        upload_failed = False
        try:
            if ctx.get("master_drive") is not None and not args.no_upload:
                ctx["master_drive"].upload(WORK / MASTER_NAME)
                if ctx.get("data_folder") and (WORK / DATA_NAME).exists():
                    from ..core.drive import XLSX
                    ctx["data_folder"].put(WORK / DATA_NAME, XLSX)
            elif env("SPF_MASTER_XLSX_PATH"):
                shutil.copy2(WORK / MASTER_NAME, OUTPUT / MASTER_NAME)
                if (WORK / DATA_NAME).exists():
                    shutil.copy2(WORK / DATA_NAME, OUTPUT / DATA_NAME)
        except Exception as exc:  # noqa: BLE001 - the report of what was posted must still go out
            log.error("Master upload failed: %s", exc)
            ctx["errors"].append(f"Master not saved to Drive: {exc}")
            upload_failed = True
        path = actions_file(raised, replies, today)
        text = summary(rows, raised, replies, soon, ctx, act_dry, today)
        board = dashboard_data(rows, raised, replies, soon, ctx, act_dry, today)
        try:
            record_summary(rec, raised, replies, ctx, text, board)
        except Exception as exc:  # noqa: BLE001 - recording never stops the run
            log.warning("Shadow: summary not recorded (%s)", exc)
            rec.on = False
        if args.no_telegram:
            print(text)
        else:
            telegram.send(text)
            if raised or replies:
                telegram.send_document(path, f"AJIO SPF actions {today:%d-%m-%Y}")
        dashboard.publish("ajio_spf", board)
        return 1 if upload_failed else 0
    except Exception as exc:
        # Tickets / replies already posted are never lost: their list still goes out.
        if any(posted(r) or r.get("result") == "sent" for r in raised + replies):
            try:
                path = actions_file(raised, replies, today)
                if not args.no_telegram:
                    telegram.send_document(path, f"AJIO SPF actions {today:%d-%m-%Y} (run failed afterwards)")
            except Exception as inner:  # noqa: BLE001
                log.error("Could not send the actions file: %s", inner)
        exc.notes = list(ctx["errors"])
        raise


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py ajio-spf", description="Daily AJIO SPF claim run")
    p.add_argument("--dry-run", choices=("0", "1"), default=None, help="override SPF_DRY_RUN")
    p.add_argument("--no-upload", action="store_true", help="build locally, do not write the master to Drive")
    p.add_argument("--master-only", action="store_true",
                   help="update the master only: no tickets raised, no replies")
    p.add_argument("--disputes", action="store_true",
                   help="master + only the delivery-dispute tickets due, no replies (the 9 AM run between Wed and Sat)")
    p.add_argument("--no-telegram", action="store_true", help="do not send the Telegram message")
    return run_bot("AJIO SPF run", p, run, argv, key="ajio_spf")
