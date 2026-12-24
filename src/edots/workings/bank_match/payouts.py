"""What each portal says it paid, payout by payout, from the saved PAYMENT REPORTs (Drive AGENT WORK/PORTAL REPORTS), the same
files the business report and the payment reconciliation read. Nothing is asked from a portal.

Myntra    every payout (UTR) of the month with its amount, per account, prepaid / postpaid
Flipkart  Settled Transactions: every sheet's settlement value by NEFT ID (orders, SPF, storage, ads, fines ...); together they
          must be the file's own Net Bank Settlement. Flipkart rounds each line, so a payout differs from the bank by paise
AJIO      the SRM ledger's KP lines by clearing document (one document has a line per vendor code, some of them minus)
"""
from __future__ import annotations

import csv
import re
from dataclasses import dataclass
from datetime import date, datetime
from pathlib import Path

PORTALS = ("MYNTRA", "FLIPKART", "AJIO")
NOT_MONEY = {"Report Help", "Summary of report", "GST_Details"}     # sheets of Settled Transactions that hold no payout


@dataclass
class Payout:
    portal: str
    account: str
    kind: str           # prepaid / postpaid, "" when the portal does not say
    ref: str            # UTR, NEFT ID or AJIO's clearing document
    day: date
    amount: float


def myntra(path: Path, account: str) -> list[Payout]:
    out: dict[str, Payout] = {}
    with path.open(encoding="utf-8-sig", newline="") as f:
        reader = csv.DictReader(f)
        if missing := {"paymentDate", "paymentMethod", "utrNumber", "paymentAmount"} - set(reader.fieldnames or []):
            raise ValueError(f"{path.name}: no column {', '.join(sorted(missing))}")
        for r in reader:
            if r["utrNumber"] not in out:
                out[r["utrNumber"]] = Payout("MYNTRA", account, (r["paymentMethod"] or "").lower(), r["utrNumber"],
                                             date.fromisoformat(r["paymentDate"][:10]), round(float(r["paymentAmount"]), 2))
    return list(out.values())


def flipkart(path: Path) -> list[Payout]:
    from ..business_report.flipkart import bank_paid
    from ..core.tables import sheet_names
    from ..notices.money import settled_table
    total: dict[str, float] = {}
    day: dict[str, date] = {}
    kind: dict[str, str] = {}
    for sheet in sheet_names(path):
        if sheet in NOT_MONEY:
            continue
        for r in settled_table(path, sheet):
            ref = str(r.get("NEFT ID") or "").strip()
            if not ref:
                continue
            value = next((v for k, v in r.items() if "Settlement Value" in k), None)
            total[ref] = total.get(ref, 0) + float(value or 0)
            if r.get("Payment Date"):
                day[ref] = date.fromisoformat(str(r["Payment Date"]).strip()[:10])
            if r.get("Neft Type"):
                kind[ref] = str(r["Neft Type"]).strip().lower()
    if undated := set(total) - set(day):
        raise ValueError(f"{path.name}: {len(undated)} payouts without a payment date")
    paid = bank_paid([(path, datetime(2000, 1, 1))], [])
    net = paid["Net Bank Paid"][0] if paid is not None else None
    if net is None or abs(net - sum(total.values())) > 1:
        raise ValueError(f"{path.name}: its payouts do not add up to its own Net Bank Settlement (Flipkart changed the layout?)")
    return [Payout("FLIPKART", "", kind.get(ref, ""), ref, day[ref], round(v, 2)) for ref, v in total.items()]


def ajio(path: Path) -> list[Payout]:
    from ..core.tables import read_excel_text
    d = read_excel_text(path)
    if missing := {"DT", "CLEARINGDOC", "CLEARINGDOCUMENTDATE", "AMOUNT"} - set(d.columns):
        raise ValueError(f"{path.name}: no column {', '.join(sorted(missing))}")
    out: dict[str, Payout] = {}
    for r in d.filter(d["DT"] == "KP").unique(maintain_order=True).iter_rows(named=True):     # a line listed twice counts once
        ref = str(r["CLEARINGDOC"] or "").strip()
        text = str(r["CLEARINGDOCUMENTDATE"] or "").strip()[:10]
        when = datetime.strptime(text, "%d.%m.%Y" if re.match(r"\d\d\.", text) else "%Y-%m-%d").date()
        p = out.setdefault(ref, Payout("AJIO", "", "", ref, when, 0.0))
        p.amount = round(p.amount + float(r["AMOUNT"]), 2)
    return list(out.values())


def read(portal: str, path: Path, account: str = "") -> list[Payout]:
    got = {"MYNTRA": lambda: myntra(path, account), "FLIPKART": lambda: flipkart(path), "AJIO": lambda: ajio(path)}[portal]()
    if not got:
        raise ValueError(f"{path.name}: no payout in it")
    return got
