"""Bank match (7 PM, when there is something new): what each portal says it paid against the owner's Tally bank file.

The owner saves Tally's bank ledger of the month in Drive AGENT WORK/BANK REMIDANCE/INPUT (never changed here). Every bank file
there is read, and for its months the payouts of the saved PAYMENT REPORTs of Myntra, Flipkart and AJIO, payout by payout
(UTR). Rules: match.py. Nothing is asked from a portal.

Output: AGENT WORK/BANK REMIDANCE/OUTPUT/BANK MATCH.xlsx (the same file every run: SUMMARY, TO CHECK, ALL PAYOUTS, NOTES,
SOURCES), a short Telegram message with the Excel, and the dashboard's Bank page. With --if-new a run whose bank files and
payment reports are the ones of the last result ends at once and says nothing.
"""
from __future__ import annotations

import argparse
import logging
import re
import tempfile
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import dashboard, telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..core.drive import DriveFolder, agent_folder
from ..core.portal_reports import KINDS, label, listing
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from ..myntra_expense.pipeline import _rs as rupees
from ..portals.myntra import ACCOUNTS
from . import bank, match, payouts

log = logging.getLogger("bindal.bank_match")

FOLDER, INPUT, OUTPUT = "BANK REMIDANCE", "INPUT", "OUTPUT"      # the owner's own folder names
FILE = "BANK MATCH.xlsx"
SOURCES = "SOURCES"
DASH_ROWS = 300
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"


@dataclass
class Result:
    files: list[bank.BankFile]
    months: list[date]                  # the months the bank files cover
    rows: list[match.Row]
    summary: list[dict]
    notes: list[str] = field(default_factory=list)

    @property
    def check(self) -> list[match.Row]:
        """What to look at, the largest first."""
        return sorted((r for r in self.rows if r.status in match.TODO), key=lambda r: -amount(r))


def amount(r: match.Row) -> float:
    return r.payout.amount if r.payout else r.credit.amount


def months_of(files: list[bank.BankFile]) -> list[date]:
    out = set()
    for f in files:
        m = match.first(f.start)
        while m <= f.end:
            out.add(m)
            m = match.first(m + timedelta(days=32))
    return sorted(out)


def report_months(months: list[date]) -> list[date]:
    """The bank months and the month before each: its last payouts reach the bank in the new month."""
    return sorted({*months, *(match.first(m - timedelta(days=1)) for m in months)})


def read_reports(found: dict[str, dict[date, dict[str, Path | None]]], months: list[date], notes: list[str],
                 ) -> tuple[list[payouts.Payout], set[tuple[str, date]]]:
    """(every payout, the (portal, month) whose reports are all there and whole). found: portal -> month -> report name -> its
    downloaded file."""
    out: dict[tuple[str, str], payouts.Payout] = {}
    whole: set[tuple[str, date]] = set()
    for portal, by_month in found.items():
        account = re.compile(rf"^{portal} (?:(\w+) )?{KINDS['payment']} ")
        seen: dict[date, set[str]] = {}
        broken: set[date] = set()
        for m, files in by_month.items():
            for name, path in sorted(files.items()):
                who = (account.match(name) or [None, ""])[1] or ""
                seen.setdefault(m, set()).add(who)
                if " PARTIAL" in name:
                    broken.add(m)
                    notes.append(f"{name}: days are missing in it")
                try:
                    if path is None:
                        raise ValueError(f"{name}: not downloaded")
                    for p in payouts.read(portal, path, who):
                        out.setdefault((portal, p.ref), p)
                except Exception as exc:  # noqa: BLE001 - the other reports still count; this one is named
                    log.exception("%s not read", name)
                    broken.add(m)
                    notes.append(f"Not read: {str(exc)[:160]}")
        accounts = set().union(*seen.values()) if seen else set()
        for m in by_month:
            gone = sorted(accounts - seen.get(m, set()))
            if gone and m in seen:
                notes.append(f"{portal.title()} {', '.join(gone)}: no payment report of {label(m)}")
            if m in seen and not gone and m not in broken:
                whole.add((portal, m))
            elif m not in seen and m in months:
                notes.append(f"{portal.title()}: no payment report of {label(m)}, its bank entries are not checked")
        if portal == "MYNTRA" and accounts and (never := sorted(set(ACCOUNTS) - accounts)):
            notes.append(f"Myntra {', '.join(never)}: no payment report in these months, so its payouts, if any, are not known")
    return list(out.values()), whole


def build(files: list[bank.BankFile], found: dict, notes: list[str], today: date) -> Result:
    """files: newest first."""
    credits, to_portals = bank.merge(files)
    months = months_of(files)
    paid, whole = read_reports(found, months, notes)
    rows = match.match(paid, credits, [(f.start, f.end) for f in files], whole)
    if nothing := sum(p.amount <= match.EXACT and match.first(p.day) in months for p in paid):
        notes.append(f"{nothing} payouts are zero or minus: no money comes for them")
    if to_portals:
        notes.append(f"{len(to_portals)} payments to a portal from the bank ({rupees(sum(c.amount for c in to_portals))}) are not part of this match")
    gaps, m = [], months[0]
    while m < match.first(today):
        if m not in months:
            gaps.append(label(m))
        m = match.first(m + timedelta(days=32))
    if gaps:
        notes.append(f"No Tally bank file yet for {', '.join(gaps)}")
    return Result(files, months, rows, match.summary(rows, credits, months, whole), notes)


def sheets(r: Result, sources: list[tuple[str, str]]) -> dict:
    total = []
    for m in r.months:
        mine = [s for s in r.summary if s["month"] == m]
        total += [*mine, {"month": m, "portal": "ALL", "received": round(sum(s["received"] for s in mine), 2), "state": "Tally's total received"}]
    cols = {"MONTH": "month", "PORTAL": "portal", "PAYOUTS": "payouts", "PORTAL SAYS PAID": "paid", "FOUND IN BANK": "found",
            "NOT IN BANK": "missing", "PAYOUTS NOT IN BANK": "missing_count", "MAY STILL COME": "soon", "RECEIVED IN BANK": "received",
            "RECEIVED WITH NO PAYOUT": "unknown", "RESULT": "state"}
    every = []
    for x in r.rows:
        p, c = x.payout, x.credit
        note = f"One bank entry of {c.amount:,.2f} for {x.together} payouts" if x.together > 1 and c else ""
        got = None if not c else p.amount if p and x.together > 1 else c.amount
        every.append([p.day if p else None, x.portal, p.account if p else "", p.kind if p else "", p.ref if p else "", p.amount if p else None,
                      c.day if c else None, c.voucher if c else "", got, round(got - p.amount, 2) if p and got is not None else None, x.status, note])
    return {"SUMMARY": (list(cols), [[label(s["month"]).upper() if k == "month" else s.get(k) for k in cols.values()] for s in total]),
            "TO CHECK": (["DATE", "PORTAL", "ACCOUNT", "TYPE", "UTR / TALLY VOUCHER", "AMOUNT", "PROBLEM", "WHAT TO DO"],
                         [[x.day, x.portal, x.payout.account if x.payout else "", x.payout.kind if x.payout else "",
                           x.payout.ref if x.payout else x.credit.voucher, amount(x), x.status, match.TODO[x.status]] for x in r.check]),
            "ALL PAYOUTS": (["PAYOUT DATE", "PORTAL", "ACCOUNT", "TYPE", "UTR", "PORTAL SAYS PAID", "BANK DATE", "TALLY VOUCHER",
                             "RECEIVED IN BANK", "DIFFERENCE", "RESULT", "NOTE"], every),
            "NOTES": (["NOTE"], [[n] for n in r.notes]),
            SOURCES: (["FILE", "VERSION"], sources)}


def last_sources(path: Path | None) -> set[tuple[str, str]]:
    """(file, version) the last result was made from."""
    if path is None:
        return set()
    from ..core.tables import read_excel_text, sheet_names
    if SOURCES not in sheet_names(path):
        return set()
    return {(str(a), str(b)) for a, b in read_excel_text(path, SOURCES).select("FILE", "VERSION").rows()}


def message(r: Result) -> str:
    esc, count = telegram.esc, lambda n, what: f"{n} {what}" + ("" if n == 1 else "s")
    last = r.months[-3:]
    lines = [f"🏦 <b>Bank match · {', '.join(map(label, last))}</b>", "<i>what the portals say they paid, against the Tally bank file</i>"]
    for m in last:
        body = [f"{'':<9}{'Paid':>11}{'In bank':>11}"]
        for s in r.summary:
            if s["month"] == m and s["portal"] != "OTHERS":
                known = s["paid"] is not None
                body.append(f"{s['portal'].title():<9}{format(s['paid'], ',.0f') if known else '-':>11}{s['found'] if known else s['received']:>11,.0f}")
        lines += ["", f"<b>{label(m)}</b>", "<pre>" + esc("\n".join(body)) + "</pre>"]
    missing, unknown = [x for x in r.check if x.payout], [x for x in r.check if not x.payout]
    if missing:
        lines.append(f"❗ <b>{count(len(missing), 'payout')} not in the bank: {rupees(sum(map(amount, missing)))}</b>")
        lines += [f"• {esc(' '.join(filter(None, (x.portal.title(), x.payout.account))))} {x.day:%d %b}: {rupees(amount(x))}" for x in missing[:8]]
    elif any(s["payouts"] for s in r.summary):
        lines.append("✅ Every payout in the reports that is due is in the bank")
    if unknown:
        lines.append(f"❔ In the bank, but in no payment report: {count(len(unknown), 'credit')}, {rupees(sum(map(amount, unknown)))}")
    if any(s["paid"] is None and s["portal"] != "OTHERS" for s in r.summary if s["month"] in last):
        lines.append("<i>- : no whole payout report, only the money received is shown</i>")
    if r.notes:
        lines += ["", *[f"⚠️ {esc(n)}" for n in r.notes]]
    return "\n".join(lines)


def dashboard_data(r: Result, file_id: str = "") -> dict:
    return {"from": min(f.start for f in r.files), "to": max(f.end for f in r.files), "months": [{**s, "month": f"{s['month']:%Y-%m}"} for s in r.summary],
            "check_count": len(r.check),
            "check": [{"date": x.day, "portal": x.portal, "account": x.payout.account if x.payout else "", "kind": x.payout.kind if x.payout else "",
                       "ref": x.payout.ref if x.payout else x.credit.voucher, "amount": amount(x), "in_bank": x.payout is None,
                       "todo": match.TODO[x.status]} for x in r.check[:DASH_ROWS]],
            "notes": r.notes, "file": f"https://drive.google.com/file/d/{file_id}/view" if file_id else ""}


def run(args) -> int:
    work = Path(tempfile.mkdtemp(prefix="bank_match_"))
    notes: list[str] = []
    top = agent_folder(FOLDER)
    source = top.subfolder(INPUT) if top else None
    if not top or not source:
        raise RuntimeError(f"Drive AGENT WORK/{FOLDER}/{INPUT} not found: the Tally bank files are read from there")
    listed = {n: f for n, f in source.children().items() if n.strip().lower().endswith(".xlsx") and f["mimeType"] != DriveFolder.FOLDER}
    files = []
    for name, meta in sorted(listed.items(), key=lambda x: x[1].get("modifiedTime") or "", reverse=True):
        try:
            files.append(bank.read(source.cached(name, work / "bank", meta)))    # type: ignore[arg-type]
        except Exception as exc:  # noqa: BLE001 - the other months still count; this one is named
            log.exception("%s not read", name)
            notes.append(f"Bank file left out: {str(exc)[:200]}")
    if not files:
        if listed:
            raise RuntimeError("No Tally bank file could be read: " + "; ".join(notes))
        log.info("No Tally bank file in %s/%s yet", FOLDER, INPUT)
        return 0
    wanted = report_months(months_of(files))
    reports = {p: listing(p, wanted, "payment") for p in payouts.PORTALS}
    metas = [*listed.items(), *(x for by in reports.values() for of in by.values() for x in of.items())]
    sources = sorted((n, str(f.get("md5Checksum") or f.get("modifiedTime") or "")) for n, f in metas)
    out_folder = top.subfolder(OUTPUT)
    if args.if_new and set(sources) == last_sources(out_folder.download(FILE, work / "last.xlsx") if out_folder else None):
        log.info("Bank files and payment reports are the ones of the last result: nothing to say")
        return 0
    found = {p: {m: {n: source.cached(n, work / p, f) for n, f in of.items()} for m, of in by.items()} for p, by in reports.items()}
    r = build(files, found, notes, date.today())
    path = write_sheets(output_dir("bank_match") / FILE, sheets(r, sources), header_format=ACCENT2_HEADER, freeze=True, autofilter=True,
                        auto_width=True, max_width=70)
    log.info("Bank match %s: %d payouts and bank entries, %d to check", ", ".join(label(m) for m in r.months), len(r.rows), len(r.check))
    text = message(r)
    file_id = ""
    if not args.no_upload:
        file_id = agent_folder(FOLDER, OUTPUT, create=True).put(path, XLSX)    # type: ignore[union-attr]
        dashboard.publish("bank_match", dashboard_data(r, file_id))
    if args.no_telegram:
        print(text)
        return 0
    telegram.send(text)
    telegram.send_document(path, f"📎 <b>Bank match</b> · made {datetime.now():%d %b}, {len(r.check)} to check")
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py bank-match", description="What each portal says it paid against the Tally bank file")
    p.add_argument("--if-new", action="store_true", help="do nothing when the bank files and payment reports are those of the last result")
    p.add_argument("--no-telegram", action="store_true", help="print the message instead of sending it")
    p.add_argument("--no-upload", action="store_true", help="a trial: Drive and the dashboard keep the last result")
    return run_bot("Bank match", p, run, argv, key="bank_match")
