"""The owner's monthly Tally bank file (AGENT WORK/BANK REMIDANCE/INPUT): every credit a portal paid into the bank.

The file is Tally's ledger voucher report of the bank account in detail: a heading, the period ("1-Nov-26 to 30-Nov-26"), the
column names, then per voucher one row with its date, type, number and amount, and under it its ledger lines with the amount as
text ("1,23,456.78 Cr"). Debit is money into the bank. A party's own line stands on the other side: Cr = it paid us.

One voucher often books several bank credits of one portal: its bank lines are the single credits. When the bank side is
booked as one sum, the party's own lines are the single credits.

Only portal receipts leave this file. The people and suppliers paid from the account are never read into a result; receipts
from anyone else are only added up, so that a month's total agrees with Tally's own.
"""
from __future__ import annotations

import logging
import re
from dataclasses import dataclass, field
from datetime import date, datetime
from pathlib import Path

log = logging.getLogger("bindal.bank_match")

# the companies behind the portals, as they pay
PARTIES = (("MYNTRA", r"myntra"), ("FLIPKART", r"flipkart"), ("AJIO", r"\bajio\b|reliance retail"), ("MEESHO", r"meesho|fashnear"),
           ("NYKAA", r"nykaa|\bfsn\b"), ("AMAZON", r"amazon"), ("SNAPDEAL", r"snapdeal|acevector"), ("SLIKK", r"slikk"))
COLUMNS = ("Date", "Particulars", "Vch Type", "Vch No.", "Debit", "Credit")
PERIOD = re.compile(r"^\s*(\d{1,2}-[A-Za-z]{3}-\d{2,4})\s+to\s+(\d{1,2}-[A-Za-z]{3}-\d{2,4})\s*$")
SIDED = re.compile(r"^([\d,]+(?:\.\d+)?)\s*(Dr|Cr)$", re.I)
CENT = 0.011


@dataclass
class Credit:
    portal: str
    day: date
    voucher: str
    amount: float


@dataclass
class BankFile:
    name: str
    book: str                                                   # bank ledger and cost centre: the same book again replaces its days
    start: date
    end: date
    credits: list[Credit] = field(default_factory=list)         # one per bank credit of a portal; portal "" = received from anyone else
    to_portals: list[Credit] = field(default_factory=list)      # money paid to a portal from the account


def portal_of(party: str) -> str:
    return next((p for p, words in PARTIES if re.search(words, party, re.I)), "")


def _day(value) -> date | None:
    if isinstance(value, datetime):
        return value.date()
    if isinstance(value, date):
        return value
    for shape in ("%d-%b-%y", "%d-%b-%Y"):
        try:
            return datetime.strptime(str(value or "").strip(), shape).date()
        except ValueError:
            pass
    return None


def _money(value) -> float:
    if isinstance(value, (int, float)):
        return float(value)
    text = str(value or "").replace(",", "").strip()
    return float(text) if re.fullmatch(r"-?\d+(\.\d+)?", text) else 0.0


def _line(cells: list) -> tuple[float, str] | None:
    """(amount, "Dr" / "Cr") of a ledger line."""
    for v in cells:
        if m := SIDED.match(str(v or "").strip()):
            return float(m[1].replace(",", "")), m[2].title()
    return None


def _parts(name: str, no: str, amount: float, lines: list[tuple[str, float, str]], ledger: str) -> list[tuple[str, float]]:
    """(portal or "", amount) of the single credits of one receipt voucher; together they are its amount."""
    bank = [a for n, a, _ in lines if n == ledger]
    paid = [(portal_of(n), a) for n, a, side in lines if n != ledger and side == "Cr"]
    portals = {p for p, _ in paid}

    def same(amounts: list[float]) -> bool:
        return abs(sum(amounts) - amount) <= CENT

    if not any(portals):
        return [("", amount)]
    if len(portals) == 1:
        portal = portals.pop()
        single = [a for _, a in paid]
        # the finer side holds the single credits; a party line with a deduction beside it is not what reached the bank
        if same(single) and (len(single) > len(bank) or not same(bank)):
            return [(portal, a) for a in single]
        if same(bank):
            return [(portal, a) for a in bank]
    elif same([a for _, a in paid]):
        return paid
    raise ValueError(f"{name}: the lines of voucher {no} do not add up to its amount")


def read(path: Path) -> BankFile:
    """The portal credits of one Tally bank file. A file in another layout, or whose vouchers do not add up to Tally's own
    "Current Total", stops here."""
    from python_calamine import CalamineWorkbook
    rows = CalamineWorkbook.from_path(str(path)).get_sheet_by_index(0).to_python(skip_empty_area=False)
    head = next((i for i, r in enumerate(rows) if {"Date", "Particulars", "Debit"} <= {str(c).strip() for c in r}), None)
    if head is None:
        raise ValueError(f"{path.name}: no row with Date, Particulars and Debit (not Tally's bank ledger export?)")
    names = [str(c).strip() for c in rows[head]]
    if missing := [c for c in COLUMNS if c not in names]:
        raise ValueError(f"{path.name}: no column {', '.join(missing)}")
    at = {c: names.index(c) for c in COLUMNS}
    top = [str(c).strip() for r in rows[:head] for c in r if str(c or "").strip()]
    period = next((m for c in top if (m := PERIOD.match(c))), None)
    ledger = next((c.split(":", 1)[1].strip() for c in top if c.lower().startswith("under ledger")), "")
    centre = next((c.split(":", 1)[1].strip() for c in top if c.lower().startswith("cost centre")), "")
    if not period or not ledger:
        raise ValueError(f"{path.name}: its heading has no {'bank ledger' if period else 'period'} (Tally export in detail?)")
    start, end = _day(period[1]), _day(period[2])
    if not start or not end or end < start:
        raise ValueError(f"{path.name}: period {period[0]} not read")
    out = BankFile(path.name, f"{ledger} | {centre}", start, end)

    vouchers: list[tuple[date, str, float, float, list]] = []
    total = None
    for r in rows[head + 1:]:
        first, what = r[at["Date"]], str(r[at["Particulars"]] or "").strip()
        if day := _day(first):
            vouchers.append((day, str(r[at["Vch No."]] or "").strip(), _money(r[at["Debit"]]), _money(r[at["Credit"]]), []))
            if what and not what.startswith("("):               # a file not in detail: the party stands on the voucher's own row
                debit, credit = vouchers[-1][2:4]
                vouchers[-1][4].append((what, debit or credit, "Cr" if debit else "Dr"))
        elif str(first or "").strip().lower().startswith("current total"):
            total = _money(r[at["Debit"]]), _money(r[at["Credit"]])
        elif str(first or "").strip():
            continue                                            # Opening / Closing Balance
        elif what and vouchers and (sided := _line([r[at["Debit"]], r[at["Credit"]]])):
            vouchers[-1][4].append((what, *sided))
    if total is None:
        raise ValueError(f"{path.name}: no Current Total row, the file is cut short")
    for k, side in ((2, "Debit"), (3, "Credit")):
        if abs(sum(v[k] for v in vouchers) - total[k - 2]) > 0.05:
            raise ValueError(f"{path.name}: its vouchers do not add up to Tally's Current Total ({side})")

    for day, no, debit, credit, lines in vouchers:
        if not start <= day <= end:
            raise ValueError(f"{path.name}: voucher {no} of {day} is outside the file's period")
        if debit:
            out.credits += [Credit(portal, day, no, round(a, 2)) for portal, a in _parts(path.name, no, debit, lines, ledger)]
        elif credit:
            out.to_portals += [Credit(p, day, no, a) for n, a, side in lines if side == "Dr" and (p := portal_of(n))]
    log.info("%s: %s to %s, %d vouchers, %d portal credits", path.name, start, end, len(vouchers), sum(bool(c.portal) for c in out.credits))
    return out


def merge(files: list[BankFile]) -> tuple[list[Credit], list[Credit]]:
    """(credits, money paid to portals) of every file, the newest file first: a day of the same book is taken from the newest
    file that has it, so a month exported again, or in two parts, counts once."""
    credits, to_portals = [], []
    for i, f in enumerate(files):
        def fresh(c: Credit, newer=tuple(x for x in files[:i] if x.book == f.book)) -> bool:
            return not any(x.start <= c.day <= x.end for x in newer)
        credits += filter(fresh, f.credits)
        to_portals += filter(fresh, f.to_portals)
    return credits, to_portals
