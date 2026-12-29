"""The matching of the return reconciliation, no portal and no Drive in it: each return a portal calls delivered to us against
the pieces the warehouse booked in (the ERP's GRN lines).

A GRN piece answers one return only: an AWB with two returned pieces and one piece booked leaves one missing. A return finds its
piece by its return AWB, its forward AWB (an RTO comes back on it), then, once every return has the pieces of its own AWBs, by its
order with the same SKU (assign).

Some pieces are booked in with no order id and no AWB (12,542 of 40,567 GRN lines of Aug to Dec 2026; 9 of 10 in the first weeks of
August, 1 of 20 in December). Whose piece such a one was nobody can say, so a return it could be is TO CHECK, not NOT RECEIVED: only a
return that no booked piece can be is called not received. What it could be: the same SKU in the courier's batch of the day the return
came back. Checked on Flipkart's returns of Nov 2026: 94 of 100 booked returns are in the batch of their own day, and 58 of 100 returns
with no booking of their own have such a piece, against 8 of 100 of those that have one (chance).
"""
from __future__ import annotations

import re
from collections import defaultdict
from collections.abc import Callable
from dataclasses import asdict, dataclass, field
from datetime import date, timedelta

from ..core.config import num

MISSING = "NOT RECEIVED"                    # delivered per the portal, in no register of ours: to look for, then to claim
SHORT = "FEWER PIECES BOOKED"               # its AWB / order was booked in, with fewer pieces than came back
LOST = "LOST PER PORTAL"                    # the portal itself says it was lost on the way back
OMS_ONLY = "IN OMSGURU, NOT IN ERP"         # someone received it in OMSGuru, the ERP has no GRN: to book, not to claim
CHECK = "TO CHECK"                          # not known: no delivery date, OMSGuru could not be asked, or a piece without an id could be it
WAITING = "WAITING FOR GRN"                 # delivered in the last GRACE days: the GRN follows
RECEIVED = "RECEIVED"
CLAIMABLE = (MISSING, SHORT, LOST)          # what counts as missing
AGES = ((7, "0-7"), (30, "8-30"), (60, "31-60"), (10**6, "over 60"))
AROUND = (-1, 7)                            # the days from its delivery back a return's piece is booked in (99 of 100 within 3)
AWB = re.compile(r"(?!(?:NAN|NONE|NULL|0)$)[A-Z0-9][A-Z0-9/_-]*")
FSN = re.compile(r"[A-Z]{3}(?=.*\d)[A-Z0-9]{13}")
UNSURE_SHARE = 0.25                         # of the pieces booked in those days, with no id: more, and the register proves nothing


@dataclass
class Return:
    """One return line a portal calls delivered back to us."""
    portal: str
    order: str = ""
    item: str = ""
    return_id: str = ""
    sku: str = ""                           # as the portal writes it
    ours: str = ""                          # the SKU the warehouse books it by (MasterSheet's MASTER SKU), where it is known
    qty: int = 1
    return_awb: str = ""
    forward_awb: str = ""
    kind: str = ""                          # Customer return / RTO
    delivered: date | None = None
    value: float | None = None              # None = not known, never 0
    ticket: str = ""
    ticket_status: str = ""
    source: str = ""
    received: bool = False                  # the portal's own master already found it (GRN, OMSGuru, POD, by hand)
    settled: bool = False                   # nothing to book in: paid by the portal, never picked up, or its master found the GRN
    lost: bool = False
    status: str = ""
    missing: int = 0
    note: str = ""
    no_id: bool = False                     # received in OMSGuru, and a piece booked with no id (or another SKU) is its GRN (without_id)
    since: date | None = None               # only a piece booked in after this day answers it (from_row)
    booked: date | None = None              # the GRN day of the piece that answered it (assign)

    @property
    def key(self) -> tuple[str, str]:
        return self.portal, self.return_id or self.item or f"{self.return_awb or self.forward_awb} {self.sku}"

    def is_sku(self, sku: str) -> bool:
        return same_sku(self.sku, sku) or same_sku(self.ours, sku)


@dataclass
class Piece:
    """One piece of a GRN line."""
    sku: str
    day: date | None
    used: bool = False
    batch: date | None = None               # the day the courier brought it, by the ERP's remark ("FL AJIO MEESHO RTN 19-12-2026")
    flipkart: bool = False                  # its label holds Flipkart's product number (FSN): it is a return of Flipkart's


@dataclass
class Register:
    """The pieces the warehouse booked in, by AWB and by order; the ones booked with neither, by SKU."""
    by_awb: dict[str, list[Piece]] = field(default_factory=lambda: defaultdict(list))
    by_order: dict[str, list[Piece]] = field(default_factory=lambda: defaultdict(list))
    no_id: dict[str, list[Piece]] = field(default_factory=lambda: defaultdict(list))
    booked: dict[date, list[int]] = field(default_factory=lambda: defaultdict(lambda: [0, 0]))   # day: pieces, of them with no id

    def add(self, awbs, order: str, sku: str, qty: int, day: date | None, item: str = "", batch: date | None = None) -> None:
        """item: the ERP's item id, which holds the order id also where the ORDER ID cell is empty (a return OMSGuru did not find)."""
        ids, orders = {clean_awb(a) for a in awbs} - {""}, {order_key(order), order_of_item(item)} - {""}
        for _ in range(qty):
            piece = Piece(sku.upper(), day, batch=batch, flipkart=bool(FSN.fullmatch(str(item).strip().upper())))
            for awb in ids:
                self.by_awb[awb].append(piece)
            for o in orders:
                self.by_order[o].append(piece)
            if not ids and not orders:
                self.no_id[piece.sku].append(piece)
        if day:
            self.booked[day][0] += qty
            self.booked[day][1] += 0 if ids or orders else qty

    def unsure(self, day: date) -> bool:
        """Whether so many of the pieces booked in around that day have no id that a return of it cannot be called missing."""
        near = [n for d, n in self.booked.items() if AROUND[0] <= (d - day).days <= AROUND[1]]
        return sum(n[1] for n in near) > UNSURE_SHARE * max(1, sum(n[0] for n in near))

    def could_be(self, skus, day: date | None, order: str = "", portal: str = "") -> Piece | None:
        """A piece that may be the return's though nothing proves it: one booked in for its order under another SKU, that no return of
        the order took (a wrong size or design typed in), or one booked with no id, of the return's SKU, that the courier brought on
        the day the portal delivered it back (one with Flipkart's own product number: in the days after it too, and no other portal's
        return). It then answers that return only."""
        for p in self.by_order.get(order_key(order), ()) if order and day else ():
            if not p.used and p.day is not None and (p.day - day).days >= AROUND[0]:
                p.used = True
                return p
        for sku in filter(None, (s.upper() for s in skus)) if day else ():
            for p in [*self.no_id.get(sku, ()), *self.no_id.get(sku.partition("-")[2], ())]:
                if p.used or p.flipkart and portal not in ("", "Flipkart"):
                    continue
                came = p.day if p.flipkart or not p.batch else None         # else only the batch's own day counts
                if p.batch == day or came is not None and 0 <= (came - day).days <= grace_days():
                    p.used = True
                    return p
        return None


def grace_days() -> int:
    """How long the GRN of a piece delivered back to us may take (Flipkart, 9 Nov to 23 Dec 2026: 99 of 100 within 3 days)."""
    return num("RETURN_RECON_GRACE_DAYS", 3)


def clean_awb(value) -> str:
    """An AWB in capitals; Flipkart writes its own as "RTr:FMPP...". Other text of a label the warehouse scanned ("(30 X 25 X 3) CM",
    "PREPAID: DO NOT COLLECT CASH") is none: until 29 Dec 2026 it was, so a piece with it was one with an id nobody looked for."""
    text = re.sub(r"^RTr:", "", str(value or "").strip(), flags=re.I).upper()
    return text if AWB.fullmatch(text) else ""


def order_key(value) -> str:
    """An order id as both sides write it. Flipkart's order (OD100000000000000100) and its items (OI:100000000000000103) share
    the first 16 digits: checked on every return of Nov-26 that has both."""
    text = str(value or "").strip().upper()
    m = re.fullmatch(r"(?:OD|OI:?)(\d{16})\d*", text)
    return f"OD{m.group(1)}" if m else text


def order_of_item(item) -> str:
    """The order id in the ERP's item id, "" when it has none: BIN-OD100000000000000100-1 (Flipkart), NAN-FN0123456789-1 (AJIO: the
    customer's order), 1000001-1000002-1000003-1 (Myntra: the 21 digits of the store order id), 100000000000000001_1 (Meesho),
    406-1000000-1000001-2 (Amazon)."""
    text = str(item or "").strip().upper()
    if m := re.fullmatch(r"(\d{7})-(\d{7})-(\d{7})-\d+(@\d+)?", text):
        return "".join(m.groups()[:3])
    m = re.fullmatch(r"(?:(?:BIN|NAN)-|EX-)?(OD\d{16,}|[EF][XN]\d{8,}|\d{3}-\d{7}-\d{7}|\d{15,})(@\d+)?[-_]\d+(@\d+)?", text)
    return order_key(m.group(1)) if m else ""


def same_sku(portal_sku: str, ours: str) -> bool:
    """The portal's SKU can have a brand prefix (LEA-, FSH- ...) the ERP's does not."""
    a, b = portal_sku.upper(), ours.upper()
    return bool(a and b) and (a == b or a.endswith("-" + b))


def assign(returns: list[Return], reg: Register, rank: Callable[[Return], int] = lambda r: 0) -> list[tuple[int, bool]]:
    """Gives every booked piece to the line it belongs to: of each line (the pieces it got, whether its AWB or order was booked in at all).

    First every line takes the pieces booked on its own AWBs (its SKU, then anything on them: a wrong item is still a parcel that
    came). Only what is left then goes by order and SKU, to the line that came back nearest before the piece was booked: Flipkart's
    replacement of a returned piece is a second line of the same order and SKU, and each comes back with its own AWB. rank: who goes
    first within a step, the lowest number."""
    got, known = [0] * len(returns), [False] * len(returns)
    turn = sorted(range(len(returns)), key=lambda i: rank(returns[i]))
    waiting: dict[str, list[int]] = defaultdict(list)       # order -> the lines that still look for a piece

    def fits(i: int, p: Piece) -> bool:
        r = returns[i]
        return got[i] < r.qty and not p.used and not (r.since and (p.day is None or p.day <= r.since))

    def give(i: int, p: Piece) -> None:
        p.used, returns[i].booked, got[i] = True, p.day, got[i] + 1

    for same in (True, False):
        for i in turn:
            for awb in filter(None, (returns[i].return_awb, returns[i].forward_awb)):
                for p in reg.by_awb.get(awb, ()):
                    known[i] = True
                    if fits(i, p) and (not same or returns[i].is_sku(p.sku)):
                        give(i, p)
    for i in turn:
        if returns[i].order:
            key = order_key(returns[i].order)
            known[i] |= any(returns[i].is_sku(p.sku) for p in reg.by_order.get(key, ()))
            if got[i] < returns[i].qty:
                waiting[key].append(i)

    def far(i: int, p: Piece) -> tuple[int, int, int]:
        day, back = p.batch or p.day, returns[i].delivered
        gap = (day - back).days if day and back else None
        return rank(returns[i]), 1 if gap is None else 0 if gap >= AROUND[0] else 2, abs(gap or 0)

    for order, lines in waiting.items():
        for p in sorted(reg.by_order.get(order, ()), key=lambda p: p.day or date.max):
            able = [i for i in lines if returns[i].is_sku(p.sku) and fits(i, p)]
            if able:
                give(min(able, key=lambda i: far(i, p)), p)
    return list(zip(got, known, strict=True))


def match(returns: list[Return], reg: Register, today: date, grace: int, first: date | None = None) -> None:
    """Sets status and missing on every return. The ones a master already found take their pieces first; one of them the ERP has no piece
    of is to book in, when it came back since the register's first day (first) and not in days whose pieces mostly have no id."""
    def to_book(r: Return) -> bool:
        return bool(first and r.delivered and first <= r.delivered < today - timedelta(days=grace) and not r.settled and not reg.unsure(r.delivered))
    turn = sorted(returns, key=lambda r: (not r.received, r.delivered or date.max))
    for r, (got, known) in zip(turn, assign(turn, reg, lambda r: not r.received), strict=True):
        r.missing = 0
        if r.received and got < r.qty and to_book(r):
            r.status, r.missing, r.note = OMS_ONLY, r.qty - got, f"Received per the {r.source}"
            continue
        if r.received or got >= r.qty:
            r.status = RECEIVED
            continue
        r.missing = r.qty - got
        if r.lost:
            r.status = LOST
        elif r.delivered is None:
            r.status, r.note = CHECK, "The portal gives no delivery date"
        elif (today - r.delivered).days <= grace:
            r.status = WAITING
        else:
            r.status = SHORT if known or r.since else MISSING


def claims_paid(returns: list[Return], paid: dict[tuple[str, str], list[float]]) -> list[float]:
    """After OMSGuru was asked: a return still called missing or to check whose claim the portal has paid (paid: order, SKU -> amounts) is
    settled, as one Myntra paid is: nothing to look for and nothing to claim. One payment settles one return. Returns the amounts."""
    left, used = {k: list(v) for k, v in paid.items()}, []
    for r in sorted((r for r in returns if r.status in (*CLAIMABLE, CHECK)), key=lambda r: (not r.lost, r.delivered or date.max)):
        key = next((k for k, v in left.items() if v and k[0] == order_key(r.order) and r.is_sku(k[1])), None) if r.order else None
        if key:
            used.append(left[key].pop())
            r.status, r.missing, r.settled, r.note = RECEIVED, 0, True, f"The portal paid its claim: {used[-1]:,.2f}"
    return used


def without_id(returns: list[Return], reg: Register) -> int:
    """After OMSGuru was asked: the returns a piece booked with no order id and no AWB, or for the order under another SKU, could be
    (Register.could_be). One OMSGuru received is that piece, so there is nothing left to book; one still called missing is TO CHECK, with
    that piece in its note. One with a ticket stays as it is: its claim is at the portal. Returns how many pieces are to check for it."""
    n = 0
    ask = [r for r in returns if r.status == OMS_ONLY or r.status in (MISSING, SHORT) and not r.ticket]
    for r in sorted(ask, key=lambda r: (r.status != OMS_ONLY, r.delivered or date.max)):
        piece = reg.could_be([r.sku, r.ours], r.delivered, r.order, r.portal)
        if piece and r.status == OMS_ONLY:
            r.status, r.missing, r.booked, r.no_id = RECEIVED, 0, piece.day, True
        elif piece:
            r.status, r.note = CHECK, (f"A piece of this SKU was booked in on {piece.day:%d-%m-%Y} with no order id or AWB: is it this one?"
                                       if r.is_sku(piece.sku) else
                                       f"This order's piece was booked in on {piece.day:%d-%m-%Y} as {piece.sku}: is it this one?")
            n += r.missing
    return n


def days(r: Return, today: date) -> int | None:
    return (today - r.delivered).days if r.delivered else None


def age(r: Return, today: date) -> str:
    n = days(r, today)
    return "no date" if n is None else next(name for top, name in AGES if n <= top)


def summary(returns: list[Return], today: date) -> list[dict]:
    """Per portal: pieces delivered, received, waiting, to check, missing (its value where known), claimed or not. Pieces, not
    lines; a value covers the missing pieces only."""
    groups: dict[str, list[Return]] = defaultdict(list)
    for r in returns:
        groups[r.portal].append(r)
    out = []
    for portal, rs in groups.items():
        gone = [r for r in rs if r.status in CLAIMABLE]
        known = [r for r in gone if r.value is not None]
        ages = dict.fromkeys([name for _, name in AGES], 0)
        for r in gone:
            a = age(r, today)
            ages[a] = ages.get(a, 0) + r.missing
        def left(status):
            return sum(r.missing for r in rs if r.status == status)
        delivered = sum(r.qty for r in rs)
        out.append({"portal": portal, "delivered": delivered, "received": delivered - sum(r.missing for r in rs),
                    "waiting": left(WAITING), "oms_only": left(OMS_ONLY), "check": left(CHECK),
                    "missing": sum(r.missing for r in gone),
                    "value": round(sum(r.value / r.qty * r.missing for r in known), 2) if known else None,
                    "valued": sum(r.missing for r in known),
                    "claimed": sum(r.missing for r in gone if r.ticket), "ages": ages})
    return sorted(out, key=lambda s: (-s["missing"], s["portal"]))


COLUMNS = {"PORTAL": "portal", "STATUS": "status", "DAYS": "", "DELIVERED ON": "delivered", "RETURN TYPE": "kind",
           "ORDER ID": "order", "ITEM ID": "item", "RETURN ID": "return_id", "SKU": "sku", "QTY": "qty",
           "QTY MISSING": "missing", "RETURN AWB": "return_awb", "FORWARD AWB": "forward_awb", "VALUE": "value",
           "TICKET ID": "ticket", "TICKET STATUS": "ticket_status", "NOTE": "note", "SOURCE": "source", "CHECKED ON": ""}


def row(r: Return, today: date) -> dict:
    values = asdict(r)
    extra = {"DAYS": days(r, today), "CHECKED ON": today}
    return {head: values[name] if name else extra[head] for head, name in COLUMNS.items()}


def from_row(d: dict) -> Return:
    """A row of the last workbook (text cells) as a return again; its status is worked out anew. A row with fewer pieces than came
    back needs a piece booked since: the ones booked before answered returns that may be older than the source's window now."""
    def text(head):
        return str(d.get(head) or "").strip()

    def day(head):
        return date.fromisoformat(text(head)[:10]) if text(head) else None
    short = text("STATUS") == SHORT
    return Return(portal=text("PORTAL"), order=text("ORDER ID"), item=text("ITEM ID"), return_id=text("RETURN ID"), sku=text("SKU"),
                  qty=int(float((text("QTY MISSING") if short else text("QTY")) or 1)), return_awb=text("RETURN AWB"), forward_awb=text("FORWARD AWB"),
                  kind=text("RETURN TYPE"), delivered=day("DELIVERED ON"),
                  value=float(text("VALUE")) if text("VALUE") else None, ticket=text("TICKET ID"),
                  ticket_status=text("TICKET STATUS"), source=text("SOURCE"), lost=text("STATUS") == LOST,
                  since=day("CHECKED ON") if short else None)
