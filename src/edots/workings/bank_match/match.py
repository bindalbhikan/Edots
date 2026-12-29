"""The rules of the bank match: every payout a portal reports against the credits of the Tally bank file.

A payout is in the bank when a credit of the same portal has its amount, on its payout date or up to LATE_DAYS after it (a
weekend or a bank holiday). The same amount to the paisa is matched first; then within a rupee at most (Flipkart rounds every
order line, so its payouts differ by paise). What is still open on both sides is tried as one: a bank entry that is the sum
of all open payouts of one day.

Payout   In the bank · Not in the bank · Bank file ends too soon (the days it may still come are not in a bank file yet)
Credit   No payout in the portal's report · Not checked (that month's payment report is missing or not whole)

Portals whose payouts are in no report (Meesho, Nykaa, Amazon, Snapdeal) are only added up: received, not checked.
"""
from __future__ import annotations

from collections import defaultdict
from dataclasses import dataclass
from datetime import date, timedelta

from .bank import Credit
from .payouts import PORTALS, Payout

LATE_DAYS = 7                   # Oct and Nov 2026: same day, once 3 days (a weekend)
EXACT = 0.011
IN_BANK, NOT_IN_BANK, TOO_SOON = "In the bank", "Not in the bank", "Bank file ends too soon"
NO_PAYOUT, NOT_CHECKED = "No payout in the portal's report", "Not checked, payment report missing"
# a month's result, by (a payout is not in the bank, the bank has portal money no payout explains)
TO_CHECK = {(True, False): "Payout not in the bank", (False, True): "Bank has money with no payout", (True, True): "Payout not in the bank, and bank money with no payout"}
TODO = {NOT_IN_BANK: "Look for it in the bank statement by its UTR; if it never came, ask the portal",
        NO_PAYOUT: "Find what it is for: the portal's payment report does not have it"}


@dataclass
class Row:
    """One payout, one bank credit, or both when they belong together."""
    portal: str
    status: str
    payout: Payout | None = None
    credit: Credit | None = None
    together: int = 1           # payouts the bank entry holds

    @property
    def day(self) -> date:
        return self.payout.day if self.payout else self.credit.day      # type: ignore[union-attr]


def tolerance(amount: float) -> float:
    return max(0.05, min(1.0, abs(amount) * 0.0005))


def first(day: date) -> date:
    return day.replace(day=1)


def pair(payouts: list[Payout], credits: list[Credit]) -> tuple[list[tuple[int, int, int]], set[int], set[int]]:
    """[(payout, credit, payouts in that credit)] by index, and the open payouts and credits, of one portal."""
    near = []
    by_day = defaultdict(list)
    for j, c in enumerate(credits):
        by_day[c.day].append(j)
    for i, p in enumerate(payouts):
        for lag in range(LATE_DAYS + 1):
            for j in by_day.get(p.day + timedelta(days=lag), ()):
                gap = abs(credits[j].amount - p.amount)
                if gap <= tolerance(p.amount):
                    near.append((gap > EXACT, lag, gap, i, j))
    found, open_p, open_c = [], set(range(len(payouts))), set(range(len(credits)))
    for *_, i, j in sorted(near):
        if i in open_p and j in open_c:
            found.append((i, j, 1))
            open_p.discard(i)
            open_c.discard(j)
    for j in sorted(open_c, key=lambda j: credits[j].day):
        for lag in range(LATE_DAYS + 1):
            day = [i for i in open_p if payouts[i].day + timedelta(days=lag) == credits[j].day]
            if len(day) > 1 and abs(sum(payouts[i].amount for i in day) - credits[j].amount) <= tolerance(credits[j].amount):
                found += [(i, j, len(day)) for i in sorted(day)]
                open_p -= set(day)
                open_c.discard(j)
                break
    return found, open_p, open_c


def match(payouts: list[Payout], credits: list[Credit], periods: list[tuple[date, date]],
          whole: set[tuple[str, date]]) -> list[Row]:
    """Every payout dated in a bank file and every credit that has no payout. periods: the days the bank files cover;
    whole: (portal, first of month) whose payment report is there and whole."""
    covered = {a + timedelta(days=n) for a, b in periods for n in range((b - a).days + 1)}
    out: list[Row] = []
    for portal in PORTALS:
        ps = [p for p in payouts if p.portal == portal and p.amount > EXACT]        # nothing or a minus: no money comes
        cs = [c for c in credits if c.portal == portal]
        found, open_p, open_c = pair(ps, cs)
        out += [Row(portal, IN_BANK, ps[i], cs[j], n) for i, j, n in found]
        for i in open_p:
            if ps[i].day in covered:
                seen = all(ps[i].day + timedelta(days=n) in covered for n in range(LATE_DAYS + 1))
                out.append(Row(portal, NOT_IN_BANK if seen else TOO_SOON, ps[i]))
        for j in open_c:
            months = {first(cs[j].day), first(cs[j].day - timedelta(days=LATE_DAYS))}
            out.append(Row(portal, NO_PAYOUT if all((portal, m) in whole for m in months) else NOT_CHECKED, credit=cs[j]))
    return sorted(out, key=lambda r: (r.day, r.portal, r.payout.account if r.payout else "~", r.payout.ref if r.payout else ""))


def summary(rows: list[Row], credits: list[Credit], months: list[date], whole: set[tuple[str, date]]) -> list[dict]:
    """One line per bank month and portal. The payouts are of that month by payout date, `received` and `unknown` are the bank's
    entries of that month, so a payout of the last days may be in the next month's `received`. Not known = None."""
    out = []
    for m in months:
        got: dict[str, float] = defaultdict(float)
        for c in credits:
            if first(c.day) == m:
                got[c.portal] += c.amount
        for portal in [*PORTALS, *sorted(set(got) - {*PORTALS, ""}), *([""] if got.get("") else [])]:
            line = {"month": m, "portal": portal or "OTHERS", "payouts": None, "paid": None, "found": None, "missing_count": None, "missing": None,
                    "soon": None, "received": round(got[portal], 2), "unknown": None,
                    "state": "No payout report, received only" if portal else "Not a portal"}
            out.append(line)
            if portal not in PORTALS:
                continue
            if (portal, m) not in whole:
                line["state"] = "Payment report missing or not whole"
                continue
            mine = [r for r in rows if r.portal == portal]
            paid = [r for r in mine if r.payout and first(r.payout.day) == m]
            money = {s: round(sum(r.payout.amount for r in paid if r.status == s), 2) for s in (IN_BANK, NOT_IN_BANK, TOO_SOON)}
            missing = sum(r.status == NOT_IN_BANK for r in paid)
            unknown = [r.credit.amount for r in mine if r.status == NO_PAYOUT and first(r.day) == m]
            line.update(payouts=len(paid), paid=round(sum(money.values()), 2), found=money[IN_BANK], missing_count=missing,
                        missing=money[NOT_IN_BANK], soon=money[TOO_SOON], unknown=round(sum(unknown), 2),
                        state=TO_CHECK[bool(missing), bool(unknown)] if missing or unknown else "Found so far" if money[TOO_SOON] else "All found")
    return out
