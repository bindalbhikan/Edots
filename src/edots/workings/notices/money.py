"""The penalties in the portals' own payment files. One row per line: positive = taken from us, negative = given back.

AJIO      the SRM ledger: ZK lines that are not the marketing contribution ("TOT Mkt") or a transfer between
          vendor codes ("Balance Trf"): order cancellation and minimum ASP charges. Not a penalty given back either: the SPF claims AJIO
          pays as one sum with no order ("SPF Claim_Jul'26-Oct'26", 28 Dec 2026)
Flipkart  Settled Transactions: sheet "Fines", and "Product Cancellation Fee" of sheet "Orders" (without its GST).
          Flipkart writes money it takes as a minus; a plus is money given back (checked against its own Net Bank
          Settlement, Oct and Nov 2026)
Myntra    the payout lines of type NOD (no order). SPF payouts, FM reimbursements and Myntra's own invoices taken from a
          payout ("M27KAIN...", in the monthly expense) are not penalties. The rest ("SplitNOD...") comes without a
          reason: it is shown as UNEXPLAINED and never added to the penalties.
"""
from __future__ import annotations

import re
from datetime import date, datetime
from pathlib import Path

COLS = ["DATE", "PORTAL", "ACCOUNT", "KIND", "AMOUNT", "REFERENCE", "TEXT"]
FINE, CANCEL, ASP, OTHER, UNEXPLAINED = ("Fine", "Order cancellation charge", "Minimum ASP charge", "Other charge",
                                         "Unexplained deduction")
# AJIO document types that are no charge: sale, return, payment, contra, GST held, payment reversed
AJIO_NOT_CHARGES = {"G4", "IC", "KP", "AB", "KG", "KE"}
AJIO_OTHER_MONEY = re.compile(r"TOT\s*Mkt|Balance\s*Trf|\bSPF", re.I)
MYNTRA_OTHER_MONEY = re.compile(r"SPF|FMReim|^M\d+KA[A-Z]*N", re.I)
OPEN = "not settled yet"          # in the text of a fine known only from Seller Hub's list
MYNTRA_PENALTY = re.compile(r"penal|fine|cancel|breach|sla", re.I)


def _day(value) -> date | None:
    text = str(value or "").strip()[:10]
    for shape in ("%Y-%m-%d", "%d.%m.%Y"):
        try:
            return datetime.strptime(text, shape).date()
        except ValueError:
            pass
    return None


def _row(day, portal: str, account: str, kind: str, amount: float, ref, text) -> dict:
    if day is None:
        raise ValueError(f"{portal} {account}: a {kind.lower()} without a readable date ({str(text)[:40]})")
    return dict(zip(COLS, (day, portal, account, kind, round(amount, 2), str(ref or "").strip(), str(text or "").strip())))


def ajio(items: list[dict]) -> list[dict]:
    """SRM ledger lines (portals/srm.py statement) -> penalty rows."""
    out, seen = [], set()
    for x in items:
        text = str(x.get("ITEM_TEXT") or "")
        if x["DOC_TYPE"].strip() in AJIO_NOT_CHARGES or AJIO_OTHER_MONEY.search(text):
            continue
        key = (x["DOC_TYPE"], x["DOC_NO"], x["FISC_YEAR"], x["amount"], text)
        if key in seen:                      # the ledger lists some lines twice (business_report/ajio.py)
            continue
        seen.add(key)
        kind = CANCEL if re.search("cancel", text, re.I) else ASP if re.search(r"\bASP", text) else OTHER
        out.append(_row(_day(x["DOC_DATE"]), "AJIO", "", kind, float(x["amount"]), x["DOC_NO"], text or x["type"]))
    return out


def settled_table(path: Path, sheet: str) -> list[dict]:
    """A sheet of Settled Transactions, whose names are in the row that starts with "NEFT ID" under a group row."""
    from ..core.tables import read_excel_text
    rows = read_excel_text(path, sheet, header=None).rows()
    at = next((i for i, r in enumerate(rows) if any(str(v or "").strip() == "NEFT ID" for v in r)), None)
    if at is None:
        raise ValueError(f"{path.name}: sheet {sheet} has no 'NEFT ID' row (Flipkart changed the layout?)")
    names = [re.sub(r"\s+", " ", str(v or "")).strip() for v in rows[at]]
    return [{n: v for n, v in zip(names, r) if n} for r in rows[at + 1:] if any(v not in (None, "") for v in r)]


def flipkart_open(live: list[dict], known: list[dict], start: date) -> list[dict]:
    """Seller Hub's own list of fines (portals/flipkart.py fines) -> penalty rows of the ones not in a payment report yet.

    `known`: the penalty rows from the payment reports. The list is used only when it agrees with them: every fine they took
    or gave back for a day from `start` on has to be in it with the same amount and sign. Raises otherwise."""
    rows = [_row(_day(x["transactionDate"]), "FLIPKART", "", FINE, float(x["penalty"]), x["transactionId"],
                 f"Fine of {_day(x['transactionDate'])}, {OPEN}") for x in live]
    listed = {(r["REFERENCE"], r["AMOUNT"]) for r in rows}
    settled = [r for r in known if r["PORTAL"] == "FLIPKART" and r["KIND"] == FINE and OPEN not in r["TEXT"]]
    paid = {(r["REFERENCE"], r["AMOUNT"]) for r in settled if (day := _day(r["TEXT"].removeprefix("Fine of "))) and day >= start}
    if not paid:
        raise ValueError("no settled fine to check Seller Hub's list against, so this month's fines are not shown")
    if wrong := paid - listed:
        raise ValueError(f"Seller Hub's list does not agree with the payment reports on {len(wrong)} of {len(paid)} fines, so this month's fines are not shown")
    done = {r["REFERENCE"] for r in settled}
    return [r for r in rows if r["REFERENCE"] not in done]


def _need(rows: list[dict], path: Path, *names: str) -> None:
    missing = [n for n in names if rows and n not in rows[0]]
    if missing:
        raise ValueError(f"{path.name}: no column {', '.join(missing)} (Flipkart changed the layout?)")


def flipkart(path: Path) -> list[dict]:
    """A Settled Transactions file -> penalty rows."""
    from ..core.tables import sheet_names
    if "Fines" not in sheet_names(path):
        raise ValueError(f"{path.name}: no sheet 'Fines' (Flipkart changed the layout?)")
    out = []
    fines = settled_table(path, "Fines")
    _need(fines, path, "Settlement Value(Rs.)", "Payment Date", "Transaction ID", "Transaction Date")
    for r in fines:
        out.append(_row(_day(r["Payment Date"]), "FLIPKART", "", FINE, -float(r["Settlement Value(Rs.)"]), r["Transaction ID"],
                        f"Fine of {_day(r['Transaction Date']) or 'an unknown day'}"))
    orders = settled_table(path, "Orders")
    _need(orders, path, "Product Cancellation Fee (Rs.)", "Payment Date", "Order item ID")
    for r in orders:
        fee = float(r["Product Cancellation Fee (Rs.)"] or 0)
        if fee:
            out.append(_row(_day(r["Payment Date"]), "FLIPKART", "", CANCEL, -fee, r["Order item ID"],
                            f"Order {r.get('Order ID') or ''}, without GST"))
    return out


def myntra(path: Path, account: str) -> tuple[list[dict], str]:
    """An account's payment file (myntra_spf/payments.py) -> (rows, what the file does not hold or "")."""
    import csv
    out, blind = [], {}
    with path.open(encoding="utf-8-sig", newline="") as f:
        reader = csv.DictReader(f)
        have = set(reader.fieldnames or [])
        # Myntra leaves a column out when no line of the month fills it: a month without NOD lines has no NOD_Comment
        # (FMCC, Sep 2026), and one whose payouts all came without lines has only the payout columns
        need = {"paymentDate", "utrNumber"} | ({"Settled_Amount"} if "Order_Type" in have else set())
        if missing := need - have:
            raise ValueError(f"{path.name}: no column {', '.join(sorted(missing))}")
        for r in reader:
            if not r.get("Order_Type"):
                blind[r["utrNumber"]] = float(r.get("paymentAmount") or 0)
                continue
            note = (r.get("NOD_Comment") or "").strip()
            if r["Order_Type"].upper() != "NOD" or MYNTRA_OTHER_MONEY.search(note):
                continue
            amount = -float(r["Settled_Amount"] or 0)
            if amount:
                out.append(_row(_day(r["paymentDate"]), "MYNTRA", account, FINE if MYNTRA_PENALTY.search(note) else UNEXPLAINED,
                                amount, r["utrNumber"], note or "No comment"))
    left = f"{len(blind)} payouts without their lines (₹{sum(blind.values()):,.0f})" if blind else ""
    return out, left
