"""Penalties and notices (owner, 24 Dec 2026): every portal's penalties, announcements and rating drops in one place.

Penalties   (money.py) AJIO from its ledger up to today; Myntra from its payouts, this month up to today; Flipkart
            from the saved monthly payment report, and this month's fines from Seller Hub's own list
Notices     what AJIO, Flipkart and Myntra (each account) announced
Standing    AJIO: each store's score; Myntra: orders fulfilled, returns, cancellations, stars; Flipkart: seller tier, breaches, cancellations;
            each beside its value a week ago. Myntra styles whose star rating fell

All of it is kept in AGENT WORK/PENALTIES AND NOTICES/PENALTIES AND NOTICES.xlsx, which is also what the next run
compares with. A source that fails is named and its old rows stay; it is never shown as "no penalty". Read only: nothing
is changed on a portal.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from collections import defaultdict
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import clients, dashboard, portal_reports, telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..core.drive import agent_folder
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from ..portals import myntra as mp
from . import money, standing as st

log = logging.getLogger("bindal.notices")

FOLDER = "PENALTIES AND NOTICES"
BOOK = "PENALTIES AND NOTICES.xlsx"
COVER_COLS = ["PORTAL", "ACCOUNT", "MONTH", "THROUGH", "NOTE"]
SHEETS = {"PENALTIES": money.COLS, "NOTICES": st.NOTICE_COLS, "STANDING": st.STANDING_COLS,
          "STYLE RATINGS": st.RATING_COLS, "COVERAGE": COVER_COLS}
DATES = {"DATE", "DAY", "DAY BEFORE", "EXPIRES", "FIRST SEEN", "THROUGH"}
NUMBERS = {"AMOUNT", "RATING", "RATINGS", "RATING BEFORE"}
MONTHS = 6             # shown, and read at the first run
OPEN_NOTE = "fines only, by their own day; what is charged on orders comes with the payment report"
KEEP_DAYS = 400        # standing: one row per measure and day


def month_start(day: date, back: int = 0) -> date:
    n = day.year * 12 + day.month - 1 - back
    return date(n // 12, n % 12 + 1, 1)


def month_end(month: date) -> date:
    return month_start(month, -1) - timedelta(days=1)


def read_book(path: Path | None) -> dict[str, list[dict]]:
    """The workbook of the last run; empty lists when there is none yet."""
    if not path or not path.exists():
        return {s: [] for s in SHEETS}
    from ..core.tables import read_excel_text

    def cell(col, v):
        if col in DATES:
            return date.fromisoformat(v[:10]) if v else None
        if col in NUMBERS:
            return None if v is None else float(v)
        return v or ""
    book = {s: [{c: cell(c, r.get(c)) for c in cols} for r in read_excel_text(path, s).to_dicts()] for s, cols in SHEETS.items()}
    for r in book["STANDING"]:          # the first run (25 Dec 2026) wrote the quarter as Myntra's whole time stamp
        r["MEASURE"] = st.quarter_name(r["MEASURE"])
    return book


def write_book(path: Path, book: dict[str, list[dict]]) -> Path:
    order = {"PENALTIES": lambda r: r["DATE"], "NOTICES": lambda r: r["DATE"] or r["FIRST SEEN"], "STANDING": lambda r: r["DAY"],
             "COVERAGE": lambda r: r["MONTH"]}
    return write_sheets(path, {s: (cols, [[r[c] for c in cols] for r in
                                          (sorted(book[s], key=order[s], reverse=True) if s in order else book[s])])
                               for s, cols in SHEETS.items()},
                        header_format=ACCENT2_HEADER, freeze=True, auto_width=True, autofilter=True)


def wanted(book: dict, portal: str, account: str, today: date, months: int) -> list[date]:
    """The months to read: the ones never read, this one, and the last one again (its file is often replaced)."""
    have = {r["MONTH"] for r in book["COVERAGE"] if (r["PORTAL"], r["ACCOUNT"]) == (portal, account)}
    return [m for back in range(months - 1, -1, -1) if (m := month_start(today, back)) and (back < 2 or f"{m:%Y-%m}" not in have)]


def put_month(book: dict, portal: str, account: str, month: date, rows: list[dict], through: date, note: str = "") -> None:
    """The month's rows in place of the ones read before."""
    name = f"{month:%Y-%m}"
    book["PENALTIES"] = [r for r in book["PENALTIES"] if (r["PORTAL"], r["ACCOUNT"], f"{r['DATE']:%Y-%m}") != (portal, account, name)] \
        + [r for r in rows if f"{r['DATE']:%Y-%m}" == name]
    book["COVERAGE"] = [r for r in book["COVERAGE"] if (r["PORTAL"], r["ACCOUNT"], r["MONTH"]) != (portal, account, name)] \
        + [dict(zip(COVER_COLS, (portal, account, name, through, note)))]


class Run:
    """One run's findings: the workbook being renewed, what failed, what to say."""

    def __init__(self, book: dict, today: date, months: int, work: Path):
        self.book, self.today, self.months, self.work = book, today, months, work
        self.failed: dict[str, str] = {}
        self.notes: list[str] = []
        self.new_notices: list[dict] = []

    def attempt(self, what: str, step) -> None:
        try:
            step()
        except Exception as exc:  # noqa: BLE001 - one source failing is named; the others are still read
            log.exception("%s not read", what)
            self.failed[what] = str(exc)[:300]

    def saved(self, portal: str, account: str, month: date) -> Path | None:
        """The month's payment report kept on Drive by portal-reports, whole or PARTIAL."""
        folder = portal_reports.month_folder(portal, month)
        base = portal_reports.file_name(portal, month, "payment", account, "")
        name = next((n for n in (folder.children() if folder else {}) if n.startswith(base)), None)
        return folder.download(name, self.work / name) if folder and name else None

    def measures(self, portal: str, account: str, got: list[tuple]) -> None:
        names = {m for m, _, _ in got}
        self.book["STANDING"] = [r for r in self.book["STANDING"] if not (r["DAY"] == self.today and r["PORTAL"] == portal
                                                                          and r["ACCOUNT"] == account and r["MEASURE"] in names)] \
            + [dict(zip(st.STANDING_COLS, (self.today, portal, account, m, str(v), better))) for m, v, better in got]

    # ---- one portal each
    def ajio(self) -> None:
        months = wanted(self.book, "AJIO", "", self.today, self.months)
        first = months[0]
        items = clients.srm().statement(first, self.today)
        if not items:
            raise RuntimeError(f"the ledger {first}..{self.today} has no lines")
        rows = money.ajio(items)
        for back in range(self.months):
            if (month := month_start(self.today, back)) >= first:
                put_month(self.book, "AJIO", "", month, rows, min(month_end(month), self.today))

    def closed_months(self, portal: str, account: str, read) -> None:
        for month in wanted(self.book, portal, account, self.today, self.months):
            if month == month_start(self.today):
                continue
            name = f"{portal} {account}".strip()
            path = self.saved(portal, account, month)
            if path is None:
                self.notes.append(f"{name}: no payment report of {month:%b %Y} on Drive")
                continue
            try:
                rows, note = read(path)
            except Exception as exc:  # noqa: BLE001 - one month's file failing is named; the other months are still read
                log.exception("%s %s not read", name, path.name)
                self.failed[f"{name} penalties of {month:%b %Y}"] = f"{type(exc).__name__}: {exc}"[:300]
                continue
            if "PARTIAL" in path.name:
                note = "; ".join(x for x in (note, "days are missing from its report") if x)
            put_month(self.book, portal, account, month, rows, month_end(month), note)

    def announced(self, portal: str, account: str, rows: list[dict]) -> None:
        """The portal's notices beside the ones known; at its first reading they are all old, so none is called new."""
        first = not any((r["PORTAL"], r["ACCOUNT"]) == (portal, account) for r in self.book["NOTICES"])
        if first:
            rows = [{**r, "FIRST SEEN": min(r["DATE"] or self.today, self.today)} for r in rows]
        self.book["NOTICES"], fresh = st.merge(self.book["NOTICES"], rows)
        self.new_notices += [] if first else fresh
        log.info("%s %s: %d notices read, %d new", portal, account, len(rows), len(fresh))

    def ajio_portal(self) -> None:
        aj = clients.ajio()

        def score():
            stores = [s for s in aj.stores() if s.get("businessModel") != "B2B"]
            got = {str(s.get("storeName") or s["id"]): st.ajio_measures(aj.seller_score(s["id"])) for s in stores}
            for name, measures in got.items():
                self.measures("AJIO", name if len(got) > 1 else "", measures)
            if not any(got.values()):
                self.notes.append("AJIO: no store had orders in the last score cycle")
        self.attempt("AJIO announcements", lambda: self.announced("AJIO", "", st.ajio_announcements(aj.announcements(), self.today)))
        self.attempt("AJIO seller score", score)

    def flipkart_portal(self) -> None:
        fk = clients.flipkart()
        # the reading of 25 Dec 2026 still kept the "report is ready" ones
        self.book["NOTICES"] = [r for r in self.book["NOTICES"] if not (r["PORTAL"] == "FLIPKART" and st.REPORT_READY.search(r["TITLE"]))]

        def fines():
            """The months whose payment report is not there yet; it takes their place when it comes."""
            start = self.today - timedelta(days=88)
            rows = money.flipkart_open(fk.fines(start, self.today), self.book["PENALTIES"], start)
            this = month_start(self.today)
            cover = {r["MONTH"]: r["NOTE"] for r in self.book["COVERAGE"] if r["PORTAL"] == "FLIPKART"}
            for month in (month_start(self.today, 1), this):
                if month == this or cover.get(f"{month:%Y-%m}", OPEN_NOTE) == OPEN_NOTE:
                    put_month(self.book, "FLIPKART", "", month, rows, min(month_end(month), self.today), OPEN_NOTE)
                    rows = [r for r in rows if f"{r['DATE']:%Y-%m}" != f"{month:%Y-%m}"]
            if rows:            # of a month whose payment report is there already: it did not hold them
                self.notes.append(f"Flipkart: {len(rows)} fines of earlier months, {_rs(sum(r['AMOUNT'] for r in rows))}, are not settled yet")
        self.attempt("Flipkart seller tier", lambda: self.measures("FLIPKART", "", st.flipkart_measures(fk.seller_tier(), fk.tier_metrics())))
        self.attempt("Flipkart notifications", lambda: self.announced("FLIPKART", "", st.flipkart_notifications(fk.notifications(), self.today)))
        self.attempt("Flipkart fines of this month", fines)

    def myntra(self, account: str) -> None:
        from ..myntra_spf.payments import account_payments
        name = f"Myntra {account}"
        self.attempt(f"{name} penalties of past months",
                     lambda: self.closed_months("MYNTRA", account, lambda p: money.myntra(p, account)))
        portal = clients.myntra(account)

        def this_month():
            path = self.work / f"{account}_payments.csv"
            month = month_start(self.today)
            if account_payments(portal, month, self.today, path)["payouts"]:
                rows, note = money.myntra(path, account)
            else:
                rows, note = [], "no payout yet"
            put_month(self.book, "MYNTRA", account, month, rows, self.today, note)

        def notices():
            self.announced("MYNTRA", account, st.announcements(portal.announcements(), account, self.today))

        def ratings():
            read, total = portal.style_ratings()
            if len(read) < total:
                self.notes.append(f"{name}: ratings of {len(read):,} of {total:,} styles read")
            self.book["STYLE RATINGS"] = [r for r in self.book["STYLE RATINGS"] if r["ACCOUNT"] != account] \
                + st.ratings(self.book["STYLE RATINGS"], account, read, self.today)

        self.attempt(f"{name} penalties of this month", this_month)
        self.attempt(f"{name} announcements", notices)
        self.attempt(f"{name} orders and returns", lambda: self.measures("MYNTRA", account, st.myntra_measures(portal.tier_overview())))
        self.attempt(f"{name} style ratings", ratings)
        try:
            self.measures("MYNTRA", account, st.scorecard(portal.scorecard()))
        except Exception as exc:  # noqa: BLE001 - the call's `param` is not known: a refusal is expected, so only a note
            log.warning("%s scorecard not read: %s", name, exc)
            self.notes.append(f"{name}: the portal did not give its quarterly stars and tier")
        clients.myntra_done(portal, account)


def new_penalties(old: list[dict], now: list[dict]) -> list[dict]:
    """A Flipkart fine is known by its number: it moves to its payment day when the payment report comes."""
    key = lambda r: (r["PORTAL"], r["ACCOUNT"], None if r["PORTAL"] == "FLIPKART" and r["KIND"] == money.FINE else r["DATE"],  # noqa: E731
                     r["KIND"], r["AMOUNT"], r["REFERENCE"])
    have = {key(r) for r in old}
    return [r for r in now if key(r) not in have]


def by_month(book: dict, today: date, months: int) -> list[dict]:
    """[{month, portals: {portal: {taken, back, unexplained, through, note}}}], oldest first. A portal with an account not
    read for the month is not in it: unknown, never 0."""
    accounts = {"AJIO": [""], "FLIPKART": [""], "MYNTRA": list(mp.ACCOUNTS)}
    cover = {(r["PORTAL"], r["ACCOUNT"], r["MONTH"]): r for r in book["COVERAGE"]}
    out = []
    for back in range(months - 1, -1, -1):
        name, portals = f"{month_start(today, back):%Y-%m}", {}
        for portal, all_accounts in accounts.items():
            read = [(a, c) for a in all_accounts if (c := cover.get((portal, a, name)))]
            if not read:
                continue
            rows = [r for r in book["PENALTIES"] if r["PORTAL"] == portal and f"{r['DATE']:%Y-%m}" == name]
            sure = [r["AMOUNT"] for r in rows if r["KIND"] != money.UNEXPLAINED]
            notes = [f"{a}: {c['NOTE']}".removeprefix(": ") for a, c in read if c["NOTE"]]
            if len(read) < len(all_accounts):
                notes.append(f"without {', '.join(a for a in all_accounts if a not in {x for x, _ in read})}")
            portals[portal] = {"taken": round(sum(a for a in sure if a > 0), 2), "back": round(-sum(a for a in sure if a < 0), 2),
                               "unexplained": round(sum(r["AMOUNT"] for r in rows if r["KIND"] == money.UNEXPLAINED), 2),
                               "through": min(c["THROUGH"] for _, c in read), "note": "; ".join(notes)}
        out.append({"month": name, "portals": portals})
    return out


def open_notices(rows: list[dict], today: date) -> list[dict]:
    """The announcements still worth reading, newest first; one sent to several accounts once, with their names."""
    out: dict[tuple, dict] = {}
    for r in rows:
        day = r["DATE"] or r["FIRST SEEN"]
        if (r["EXPIRES"] and r["EXPIRES"] < today) or day < today - timedelta(days=60):
            continue
        x = out.setdefault((r["PORTAL"], r["TITLE"], r["TEXT"], day), {"portal": r["PORTAL"], "accounts": [], "date": day, "title": r["TITLE"],
                           "text": r["TEXT"], "priority": r["PRIORITY"], "expires": r["EXPIRES"], "seen": r["FIRST SEEN"]})
        if r["ACCOUNT"] not in x["accounts"]:
            x["accounts"].append(r["ACCOUNT"])
        x["seen"] = min(x["seen"], r["FIRST SEEN"])
    return sorted(out.values(), key=lambda r: r["date"], reverse=True)


def _rs(v: float) -> str:
    from ..myntra_expense.pipeline import _rs as rupees
    return rupees(v)


def fallen(book: dict, today: date) -> tuple[set, set]:
    """What had already fallen, so that Telegram tells a fall once: (tier and value, style)."""
    return ({(s["portal"], s["account"], s["measure"], s["value"]) for s in st.compare(book["STANDING"], today) if s["worse"]},
            {(r["ACCOUNT"], r["STYLE ID"]) for r in st.falls(book["STYLE RATINGS"])})


def message(data: dict, fresh: list[dict], new_notices: list[dict], first: bool, told: tuple[set, set] = (set(), set())) -> str:
    esc, name = telegram.esc, lambda r: f"{r['PORTAL']} {r['ACCOUNT']}".strip()
    lines = ["🚨 <b>Penalties and notices</b>", f"<i>{data['day']:%d %b %Y}</i>", ""]
    for m in data["months"][-2:]:
        for portal, p in m["portals"].items():
            lines.append(f"<b>{portal}</b> {date.fromisoformat(m['month'] + '-01'):%b}: {_rs(p['taken'])} taken"
                         + (f", {_rs(p['back'])} given back" if p["back"] else "") + f" <i>(up to {p['through']:%d %b})</i>")
    if fresh and not first:
        lines += ["", "🆕 <b>New deductions</b>"]
        groups: dict[tuple, list[float]] = defaultdict(list)
        for r in fresh:
            groups[(name(r), r["KIND"])].append(r["AMOUNT"])
        lines += [f"• {esc(who)}, {esc(kind.lower())}: {_rs(sum(a))} ({len(a)})" for (who, kind), a in sorted(groups.items())]
    titles = {(r["PORTAL"], r["TITLE"]): r for r in new_notices}
    if titles and not first:
        lines += ["", "📢 <b>New from the portals</b>"] + [f"• {p}: {esc(t[:140])}" for p, t in list(titles)[:10]]
        if len(titles) > 10:
            lines.append(f"• and {len(titles) - 10} more on the dashboard")
    fell = [s for s in data["standing"] if s["worse"] and s["tier"] and (s["portal"], s["account"], s["measure"], s["value"]) not in told[0]]
    drops = [d for d in data["drops"] if (d["account"], d["style"]) not in told[1]]
    if fell or drops:
        lines += ["", "📉 <b>Ratings that fell</b>"]
        lines += [f"• {s['portal']} {s['account']}".rstrip() + f", {esc(s['measure'].lower())}: {esc(s['before'])} → {esc(s['value'])}" for s in fell]
        lines += [f"• Myntra {d['account']} style {esc(d['style'])}: {d['before']} → {d['rating']} ({d['ratings']} ratings)" for d in drops[:8]]
        if len(drops) > 8:
            lines.append(f"• and {len(drops) - 8} more styles on the dashboard")
    if not (fresh or titles or fell or drops) and not data["failed"]:
        lines += ["", "✅ Nothing new since the last run."]
    if data["failed"]:
        lines += ["", "⚠️ <b>Not read (what was known before is kept)</b>"] + [f"• {esc(k)}: {esc(v)[:140]}" for k, v in data["failed"].items()]
    return "\n".join(lines)


def summary(run: Run) -> dict:
    """What the dashboard shows (key `notices`, web/lib/types.ts Notices)."""
    book, today = run.book, run.today
    start = month_start(today, run.months - 1)
    lines = sorted((r for r in book["PENALTIES"] if r["DATE"] >= start), key=lambda r: r["DATE"], reverse=True)
    return {"day": today, "months": by_month(book, today, run.months),
            "penalties": [{k.lower(): r[k] for k in money.COLS} for r in lines[:500]], "penalties_count": len(lines),
            "notices": [{**r, "new": r["seen"] >= today - timedelta(days=3)} for r in open_notices(book["NOTICES"], today)[:100]],
            "standing": st.compare(book["STANDING"], today),
            "drops": [{"account": r["ACCOUNT"], "style": r["STYLE ID"], "rating": r["RATING"], "before": r["RATING BEFORE"],
                       "since": r["DAY BEFORE"], "ratings": int(r["RATINGS"])} for r in st.drops(book["STYLE RATINGS"], today)[:200]],
            "failed": run.failed, "notes": run.notes}


def run(args) -> int:
    today = date.fromisoformat(args.today) if args.today else datetime.now(st.IST).date()
    folder = agent_folder(FOLDER, create=not args.no_upload)
    with tempfile.TemporaryDirectory(prefix="notices_") as tmp:
        work = Path(tmp)
        before = folder.download(BOOK, work / f"before {BOOK}") if folder else None
        r = Run(read_book(before), today, MONTHS, work)
        old, told = list(r.book["PENALTIES"]), fallen(r.book, today)
        r.attempt("AJIO charges", r.ajio)
        r.attempt("Flipkart fines", lambda: r.closed_months("FLIPKART", "", lambda p: (money.flipkart(p), "")))
        r.attempt("Flipkart Seller Hub", r.flipkart_portal)
        r.attempt("AJIO Seller Central", r.ajio_portal)
        for account in mp.ACCOUNTS:
            r.attempt(f"Myntra {account}", lambda account=account: r.myntra(account))
        r.book["STANDING"] = [x for x in r.book["STANDING"] if x["DAY"] >= today - timedelta(days=KEEP_DAYS)]
        data = summary(r)
        out = write_book(output_dir("notices") / BOOK, r.book)
        if not args.no_upload:
            folder.put(out, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    text = message(data, new_penalties(old, r.book["PENALTIES"]), r.new_notices, before is None, told)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
        dashboard.publish("notices", data)
    return 1 if r.failed else 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py notices", description=__doc__.splitlines()[0])
    p.add_argument("--today", default="", help="YYYY-MM-DD: as if it were this day (default today)")
    p.add_argument("--no-upload", action="store_true", help="keep the workbook in output/notices only")
    return run_bot("Penalties and notices", p, run, argv, key="notices")


if __name__ == "__main__":
    raise SystemExit(main())
