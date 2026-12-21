"""Myntra monthly payment (owner, 10 Dec 2026): on the 3rd of every month, what Myntra paid each seller account
in the month before, to Telegram.

Source: the partner portal's Payments > Payment Summary (`/report/summary/payment-history`, type TOTAL), read on
each account's saved portal login (`portals/myntra.py` `ACCOUNTS`). A payout counts in the month of its
paymentDate. Per account: total, prepaid, postpaid and the number of payouts (UTRs); then the total of every
account read. An account whose login or payment history fails is named and left out of the total, never shown
as 0. Telegram only, nothing written.
"""
from __future__ import annotations

import argparse
import logging
from datetime import date, timedelta

from ..core import clients, dashboard, telegram
from ..core.app import run_bot
from ..core import myntra_shadow
from ..portals import myntra as mp

log = logging.getLogger("bindal.myntra_payment")

BOT = "myntra-payment"
PAYOUT_KEYS = ("paymentDate", "utrNumber", "paymentMethod", "amount")


def last_month(today: date) -> tuple[date, date]:
    end = today.replace(day=1) - timedelta(days=1)
    return end.replace(day=1), end


def _get(p, name):
    return p.get(name) if isinstance(p, dict) else getattr(p, name, None)


def _day(value) -> date:
    return value if isinstance(value, date) else date.fromisoformat(str(value)[:10])


def month_total(payouts, start: date, end: date) -> dict:
    """{total, prepaid, postpaid, payouts} of the payouts paid start..end (one per UTR)."""
    seen: dict[str, tuple[str, float]] = {}
    for p in payouts:
        if not start <= _day(_get(p, "paymentDate")) <= end:
            continue
        utr = str(_get(p, "utrNumber") or "")
        seen[utr] = (str(_get(p, "paymentMethod") or "").lower(), float(_get(p, "amount") or 0))
    pre = sum(a for m, a in seen.values() if m == "prepaid")
    post = sum(a for m, a in seen.values() if m == "postpaid")
    other = sum(a for m, a in seen.values() if m not in ("prepaid", "postpaid"))
    return {"total": round(pre + post + other, 2), "prepaid": round(pre, 2), "postpaid": round(post, 2),
            "other": round(other, 2), "payouts": len(seen)}


def read_account(account: str, start: date, end: date) -> dict:
    portal = clients.myntra(account)
    # one day each side: a payout is kept by its own paymentDate, whatever the portal's range edges do
    payouts = portal.payment_history(start - timedelta(days=1), end + timedelta(days=1))
    clients.myntra_done(portal, account)
    # Rust shadow (rust/docs/myntra.md): the payouts as read, before the month is picked out of them
    myntra_shadow.rec(BOT).add("payouts", {"account": account,
                                           "payouts": [{k: _get(p, k) for k in PAYOUT_KEYS} for p in payouts]})
    return month_total(payouts, start, end)


def _rs(v: float) -> str:
    """₹ with Indian grouping: 12,35,291.89."""
    whole, paise = f"{abs(v):.2f}".split(".")
    head, tail = whole[:-3], whole[-3:]
    while len(head) > 2:
        tail, head = f"{head[-2:]},{tail}", head[:-2]
    return ("-" if v < 0 else "") + "₹" + (f"{head},{tail}" if head else tail) + "." + paise


def message(month: date, rows: dict[str, dict], failed: dict[str, str]) -> str:
    esc = telegram.esc
    lines = [f"💰 <b>Myntra payment · {month:%b %Y}</b>", "<i>paid by Myntra in the month, per seller account</i>", ""]
    for acc, r in rows.items():
        if not r["payouts"]:
            lines.append(f"<b>{esc(acc)}</b> ({mp.SELLERS[acc]}): no payout in the month (read OK)")
            continue
        lines.append(f"<b>{esc(acc)}</b> ({mp.SELLERS[acc]}): <b>{_rs(r['total'])}</b>")
        lines.append(f"   prepaid {_rs(r['prepaid'])} · postpaid {_rs(r['postpaid'])}"
                     + (f" · other {_rs(r['other'])}" if r["other"] else "") + f" · {r['payouts']} payouts")
    if rows:
        total = sum(r["total"] for r in rows.values())
        lines += ["", f"<b>Total ({len(rows)} accounts): {_rs(total)}</b>"]
    if failed:
        lines += ["", "⚠️ <b>Not read (left out of the total)</b>"]
        lines += [f"• {esc(a)}: {esc(e)[:160]}" for a, e in failed.items()]
    return "\n".join(lines)


def run(args) -> int:
    with myntra_shadow.recording(BOT) as rec:
        return _run(args, rec)


def _run(args, rec) -> int:
    today = date.fromisoformat(args.today) if args.today else date.today()
    start, end = last_month(today)
    rows: dict[str, dict] = {}
    failed: dict[str, str] = {}
    for acc in mp.ACCOUNTS:
        try:
            rows[acc] = read_account(acc, start, end)
            log.info("%s %s: %s", acc, f"{start:%b %Y}", rows[acc])
        except Exception as exc:  # noqa: BLE001 - one account failing is named; the others are still sent
            log.exception("%s payment history not read", acc)
            failed[acc] = str(exc)
    text = message(start, rows, failed)
    rec.put("today", today)
    rec.put("start", start)
    rec.put("end", end)
    rec.put("sellers", [[a, mp.SELLERS.get(a)] for a in mp.ACCOUNTS])
    rec.put("rows", [[a, r] for a, r in rows.items()])
    rec.put("failed", [[a, e] for a, e in failed.items()])
    rec.put("text", text)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
        dashboard.publish("myntra_payment", {"month": f"{start:%Y-%m}", "accounts": rows, "failed": failed})
    return 0 if rows and not failed else 1


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--today", default="", help="YYYY-MM-DD: report the month before this day (default today)")
    return run_bot("Myntra monthly payment", p, run, argv, key="myntra_payment")


if __name__ == "__main__":
    raise SystemExit(main())
