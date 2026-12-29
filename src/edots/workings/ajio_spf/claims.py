"""Which returns need an SPF ticket today.

Rules (from the user, 2026-10-12):
  * AJIO marked the return delivered but it never reached us (no OMS Guru
    receipt, no ERP GRN, not in the manual register, no POD of the courier
    handing it to us): raise DELIVERY DISPUTE RETURNS on day 6 after the Return
    Delivered Date - AJIO takes a delivery dispute only within 7 days of the
    delivery (SOP), so the bot checks every day (2026-10-31). This holds
    even when AJIO already paid the invoice (G4), because a paid return is
    usually reversed later.
  * Return still in transit: raise NOT DELIVERED RETURNS as soon as 60 days
    have passed since the return was created (AJIO's window closes at 90).
  * AJIO's credit note (IC) does not count as a late reversal: AJIO books it
    as soon as the return is created, before the parcel moves. A paid and
    reversed return is therefore handled by the two rules above like any other.
A return that already has a ticket, or has been received, is never raised,
and neither is one the courier never picked up from the customer (COURIER
PICKUP, written by pickup.py): there is nothing for AJIO to reimburse.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from datetime import date, datetime

from openpyxl import load_workbook

DISPUTE = "DELIVERY DISPUTE RETURNS"
DISPUTE_AFTER = 6                   # days after Return Delivered Date; AJIO's dispute TAT is 7
NOT_DELIVERED = "NOT DELIVERED RETURNS"
DELIVERED_STATUSES = {"RETURN_DELIVERED", "RETURN_PROCESSED", "CREDIT_NOTE_CREATED"}


@dataclass
class Rules:
    dispute_after: int = DISPUTE_AFTER
    dispute_max: int = 365          # no practical upper limit (user, 2026-10-12)
    transit_after: int = 60         # days after Return Created Date
    transit_max: int = 90


@dataclass
class Candidate:
    return_order: str
    pob_id: str
    sub_issue: str
    reason: str
    age: int
    rows: list = field(default_factory=list)

    @property
    def first(self) -> dict:
        return self.rows[0]


def read_sheet(path) -> list[dict]:
    """The master's rows: Sheet1 and the RETURN IN TRANSIT sheet (the returns still on their way)."""
    wb = load_workbook(path, read_only=True, data_only=False)
    rows = []
    for name in ("RETURN DELIVERED", "Sheet1", "RETURN IN TRANSIT"):   # Sheet1: masters before 31 Oct 2026
        if name not in wb.sheetnames:
            continue
        it = wb[name].iter_rows(values_only=True)
        headers = [str(h).strip() if h is not None else "" for h in next(it, ())]
        rows += [dict(zip(headers, values)) for values in it if any(v not in (None, "") for v in values)]
    wb.close()
    return rows


def as_date(value) -> date | None:
    if isinstance(value, datetime):
        return value.date()
    if isinstance(value, date):
        return value
    if isinstance(value, str):
        for fmt in ("%Y-%m-%d", "%d-%m-%Y", "%d/%m/%Y"):
            try:
                return datetime.strptime(value.strip()[:10], fmt).date()
            except ValueError:
                pass
    return None


def amount(value) -> float:
    try:
        return float(value)
    except (TypeError, ValueError):
        return 0.0


def txt(value) -> str:
    if value is None:
        return ""
    if isinstance(value, float) and value.is_integer():
        return str(int(value))
    return str(value).strip()


def is_received(row: dict) -> bool:
    # OMSGURU STATUS also holds the ERP GRN ("Return Received ERP") and POD ("Return Received POD") receipts
    return ("RECEIVED" in txt(row.get("OMSGURU STATUS")).upper()
            or txt(row.get("MANUAL RETURN STATUS")).upper() == "RETURN RECEIVED")


def has_ticket(row: dict) -> bool:
    """The bot has nothing to raise here: a ticket is there, or the team wrote that AJIO took none."""
    return txt(row.get("TICKET ID")) not in ("", "#N/A", "NA", "-")


def ticket_raised(row: dict) -> bool:
    """A ticket AJIO really has: "Unable To Raise Ticket" is none."""
    return has_ticket(row) and txt(row.get("TICKET ID")).casefold() != "unable to raise ticket"


def delivered_on(row: dict) -> date | None:
    when = as_date(row.get("Return Delivered Date"))
    if when:
        return when
    delivered = (txt(row.get("3PL Delivery Status")).upper() == "RETURN DELIVERED"
                 or txt(row.get("Return Status")).upper() in DELIVERED_STATUSES)
    return as_date(row.get("Delivery Challan Date")) if delivered else None


NO_PICKUP = {"NOT PICKED UP", "PICKUP CANCELLED", "PICKUP FAILED"}


def not_picked(row: dict) -> bool:
    return txt(row.get("COURIER PICKUP")) in NO_PICKUP


def cn_accepted(row: dict) -> bool:
    """AJIO accepted the credit note: the claim is the team's (by hand), never the bot's."""
    return bool(as_date(row.get("Credit Note Acceptance date"))) \
        or txt(row.get("Credit Note Posting Status")).upper() == "POSTING_COMPLETED"


def is_cancelled(row: dict) -> bool:
    return "CANCEL" in txt(row.get("3PL Delivery Status")).upper()


def no_piece(row: dict) -> bool:
    """AJIO writes Return QTY 0 on a return the customer or AJIO called off: no parcel exists. A 0 with a Return Status or a challan, or
    whose money AJIO took back (IC), is a return all the same (25 Dec 2026: 10 in transit, 29 delivered)."""
    return (txt(row.get("Return QTY")) != "" and amount(row.get("Return QTY")) == 0 and not txt(row.get("Return Status"))
            and not txt(row.get("Delivery Challan No")) and not amount(row.get("IC REVERSE")))


def never_left(row: dict) -> bool:
    """AJIO turned an order into an RTO that the courier never took from us (its scans end before a pickup): no parcel left, none comes
    back, whatever AJIO's return status says (29 Dec 2026: 3 stood as delivered back and not received)."""
    return txt(row.get("Return Type")).upper() == "RTO" and txt(row.get("COURIER PICKUP")).upper() == "NOT PICKED UP"


def comes_back(row: dict) -> bool:
    """AJIO took the money of the return back (IC): it is real, and a pickup that was cancelled is made again, mostly with a new AWB. 29 Dec 2026:
    of 219 such returns with a cancelled pickup 189 had come back and 28 were of the last three weeks; without an IC 5 of 122 ever came."""
    return bool(amount(row.get("IC REVERSE"))) and not never_left(row)


NOT_HERE, ON_WAY, SETTLED, CALLED_OFF = "not_here", "on_way", "settled", "called_off"


def where(row: dict) -> str:
    """Where a return that the warehouse has not received stands. Only the first two are open.
    NOT_HERE    AJIO says it was delivered to us (the RETURN DELIVERED sheet): the ones to claim
    SETTLED     AJIO paid the sale and took nothing back (the master's "Payment Done"): the return never happened
    CALLED_OFF  the return or its pickup was cancelled and AJIO took no money back (comes_back), or the courier never took the order from us
                (never_left): no parcel comes
    ON_WAY      every other one"""
    if never_left(row):
        return CALLED_OFF
    if delivered_on(row):
        return NOT_HERE
    if amount(row.get("G4 PAYMENT")) and not amount(row.get("IC REVERSE")):
        return SETTLED
    if comes_back(row):
        return ON_WAY
    if is_cancelled(row) or no_piece(row) or txt(row.get("COURIER PICKUP")) == "PICKUP CANCELLED":
        return CALLED_OFF
    return ON_WAY


def never_handed_over(row: dict, today: date) -> bool:
    """The customer asked for a return and never gave the piece: AJIO paid the sale, took nothing back, and has neither a status nor a
    challan for the return when the days to claim it are over (until then it is claimed: AJIO mostly takes the money back later)."""
    made = as_date(row.get("Return Created Date"))
    return bool(made and (today - made).days > Rules().transit_max and where(row) == SETTLED and not is_received(row) and not ticket_raised(row)
                and not txt(row.get("Return Status")) and not txt(row.get("Delivery Challan No")))


def decide(row: dict, today: date, rules: Rules, accepted: bool = False) -> tuple[str, str, int] | None:
    """(sub issue type, reason, age in days) when this row needs a ticket now. Only a return whose
    credit note is still pending; accepted=True: only one whose credit note AJIO accepted (the
    claims left to the team)."""
    if is_received(row) or has_ticket(row) or not_picked(row) or not txt(row.get("RETURN ORDER NUMBER")):
        return None
    if cn_accepted(row) != accepted:
        return None
    delivered = delivered_on(row)
    if delivered:
        age = (today - delivered).days
        if rules.dispute_after <= age <= rules.dispute_max:
            paid = " (G4 paid)" if amount(row.get("G4 PAYMENT")) else ""
            return DISPUTE, f"delivered {age} days ago, not received{paid}", age
        return None
    if is_cancelled(row) or no_piece(row):
        return None
    created = as_date(row.get("Return Created Date"))
    if not created:
        return None
    age = (today - created).days
    if rules.transit_after <= age <= rules.transit_max:
        return NOT_DELIVERED, f"in transit for {age} days", age
    return None


def candidates(rows: list[dict], today: date, rules: Rules, accepted: bool = False) -> list[Candidate]:
    """One candidate per return order (a ticket covers every item of the order). accepted=True:
    the ones whose credit note AJIO accepted - claimed by the team, not the bot."""
    found: dict[str, Candidate] = {}
    for row in rows:
        verdict = decide(row, today, rules, accepted)
        if not verdict:
            continue
        rt = txt(row.get("RETURN ORDER NUMBER"))
        sub, reason, age = verdict
        cand = found.get(rt)
        if cand is None:
            found[rt] = Candidate(rt, txt(row.get("POB ID")), sub, reason, age, [row])
        else:
            cand.rows.append(row)
    return sorted(found.values(), key=lambda c: (-c.age, c.return_order))


def upcoming(rows: list[dict], today: date, rules: Rules) -> dict[str, int]:
    """How many returns cross a threshold in the next few days (for the summary)."""
    soon = {"dispute": 0, "transit": 0, "missed_dispute": 0}
    for row in rows:
        if is_received(row) or has_ticket(row) or not_picked(row):
            continue
        delivered = delivered_on(row)
        if delivered:
            age = (today - delivered).days
            if rules.dispute_after - 2 <= age < rules.dispute_after:
                soon["dispute"] += 1
            elif age > rules.dispute_max:
                soon["missed_dispute"] += 1
            continue
        created = as_date(row.get("Return Created Date"))
        if created and not is_cancelled(row) and not no_piece(row) and rules.transit_after - 7 <= (today - created).days < rules.transit_after:
            soon["transit"] += 1
    return soon


def row_facts(row: dict) -> dict:
    """The facts about one return that a ticket description or reply may quote."""
    def d(v):
        x = as_date(v)
        return f"{x:%d-%m-%Y}" if x else ""
    return {
        "return_order": txt(row.get("RETURN ORDER NUMBER")),
        "return_awb": txt(row.get("Return AWB No")),
        "return_carrier": txt(row.get("Return Carrier Name")),
        "return_created": d(row.get("Return Created Date")),
        "return_status": txt(row.get("Return Status")),
        "ajio_3pl_status": txt(row.get("3PL Delivery Status")),
        "marked_delivered_on": d(row.get("Return Delivered Date")) or d(row.get("Delivery Challan Date")),
        "delivery_challan": txt(row.get("Delivery Challan No")),
        "invoice": txt(row.get("FWD B2B INVOICE No")),
        "invoice_amount": amount(row.get("FWD B2B Invoice Amt")),
        "sku": txt(row.get("SELLER SKU")),
        "forward_awb": txt(row.get("FWD AWB")),
        "dispatched_on": d(row.get("DISPATCH DATE")),
        "g4_paid": amount(row.get("G4 PAYMENT")),
        "ic_reversed": amount(row.get("IC REVERSE")),
        "received_in_warehouse": is_received(row),
        "oms_status": txt(row.get("OMSGURU STATUS")),
        "courier_pickup": txt(row.get("COURIER PICKUP")),
        "courier_pickup_date": d(row.get("PICKUP DATE")),
        "courier_status": txt(row.get("COURIER STATUS")),
    }
