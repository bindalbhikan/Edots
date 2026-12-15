"""Label check (6 PM): ERP shipping-label prints against OMSGuru, every channel, matched on AWB.

* printed for an order OMSGuru shows cancelled (Cancel Init / Cancelled ...): stop the parcel
* printed but still not ready to ship in OMSGuru (New / Pending / Processing / Packed)
* ready to ship in OMSGuru (orders of the last 3 days) with no ERP label print: packed outside
  the ERP, so its stock was not taken off there
* label prints per packer (ERP "Created By")

ERP report 62's "Order ID" is the AWB for every portal (Myntra: the Myntra tracking number, which
OMSGuru shows too); 20 Oct 2026: 1,599 of 1,764 prints matched. Telegram only, nothing written;
the AWBs are listed in the message when they fit in one, otherwise in an attached Excel.
"""
from __future__ import annotations

import argparse
import logging
import re
from collections import Counter
from datetime import date, datetime, timedelta

from ..core import telegram
from ..core.app import run_bot
from ..core.config import num
from ..morning.pipeline import channel_line
from ..portals.erp import DISPATCH_HEADERS, DISPATCH_REPORT, Erp
from ..sale.oms_sales import order_lines
from ..sla.pipeline import OPEN
from ..core import clients, rust_shadow

log = logging.getLogger("bindal.labels")

CANCELLED = re.compile(r"^\s*cancel", re.I)


def first_prints(rows: list[dict]) -> dict[str, dict]:
    """AWB -> its first ERP label print (the line with the earliest Created On)."""
    out: dict[str, dict] = {}
    for r in rows:
        awb = str(r.get("Order ID") or "").strip().upper()
        if awb and r.get("Created On") and (awb not in out or r["Created On"] < out[awb]["Created On"]):
            out[awb] = r
    return out


def check(prints: dict[str, dict], lines: list[dict], since: datetime, rts_from: date) -> dict:
    """The three mismatch lists and the packer counts. prints: every print of the ERP window;
    since: prints from then on are checked; rts_from: ready-to-ship orders from this order day on
    must have a print in the window."""
    by_awb = {l["awb"]: l for l in lines if l["awb"]}
    recent = {k: r for k, r in prints.items() if r["Created On"] >= since}
    matched = {k: by_awb[k] for k in recent if k in by_awb}
    cancelled = [(recent[k], l) for k, l in matched.items() if CANCELLED.match(l["status"])]
    not_rts = [(recent[k], l) for k, l in matched.items() if l["status"].strip().lower() in OPEN]
    no_label = [l for l in lines if l["status"].strip().lower() == "ready to ship" and l["awb"]
                and l["awb"] not in prints and l["day"] >= rts_from]
    packers = Counter(str(r.get("Created By") or "?") for r in recent.values())
    packer_cancel = Counter(str(p.get("Created By") or "?") for p, _ in cancelled)
    return {"recent": len(recent), "matched": len(matched), "cancelled": cancelled, "not_rts": not_rts,
            "no_label": no_label, "packers": packers, "packer_cancel": packer_cancel}


def message(res: dict, names: dict[str, str], now: datetime, since: datetime, rts_from: date) -> list:
    """A telegram report: each AWB list inline when the whole report fits in one message, else in an Excel."""
    def chan(l):
        return channel_line(names.get(l["channel"], l["channel"]))

    def printed(title, items, sheet):
        return telegram.Listing(
            title,
            [f"• {telegram.esc(l['awb'])} · {telegram.esc(chan(l))} · {telegram.esc(l['status'])} · "
             f"{telegram.esc(str(p.get('Created By') or '?'))} {p['Created On']:%d %b %H:%M}" for p, l in items],
            [{"AWB": l["awb"], "Channel": chan(l), "OMSGuru status": l["status"],
              "Printed by": str(p.get("Created By") or "?"), "Printed on": p["Created On"]} for p, l in items],
            sheet)

    out = [f"🏷 <b>Label check · {now:%d %b, %I:%M %p}</b>",
           f"ERP label prints since {since:%d %b}: <b>{res['recent']}</b> · found in OMSGuru {res['matched']}"]
    if res["cancelled"]:
        out += ["", printed(f"🛑 <b>Printed for cancelled orders: {len(res['cancelled'])}</b> "
                            "(check them; hold any not handed over yet)", res["cancelled"], "Printed cancelled")]
    if res["not_rts"]:
        out += ["", printed(f"⏳ <b>Printed, not ready to ship in OMSGuru: {len(res['not_rts'])}</b>",
                            res["not_rts"], "Printed not RTS")]
    if res["no_label"]:
        per = Counter(chan(l) for l in res["no_label"])
        out += ["", f"❓ <b>Ready to ship in OMSGuru, no ERP label: {len(res['no_label'])}</b> "
                f"(orders since {rts_from:%d %b}; packed outside the ERP, stock not taken off there)",
                telegram.Listing(
                    " · ".join(f"{telegram.esc(c)} {n}" for c, n in per.most_common()),
                    [f"• {telegram.esc(l['awb'])} · {telegram.esc(chan(l))} · ordered {l['ordered']:%d %b}"
                     for l in res["no_label"]],
                    [{"AWB": l["awb"], "Channel": chan(l), "Ordered": l["ordered"]} for l in res["no_label"]],
                    "RTS no label")]
    if not (res["cancelled"] or res["not_rts"] or res["no_label"]):
        out += ["", "✅ No mismatch between ERP label prints and OMSGuru."]
    table = [f"{'Packer':<14}{'Labels':>7}{'Cncl':>6}",
             *[f"{p[:14]:<14}{n:>7}{res['packer_cancel'].get(p, 0):>6}" for p, n in res["packers"].most_common()]]
    out += ["", f"👷 <b>Packers since {since:%d %b}</b>", "<pre>" + telegram.esc("\n".join(table)) + "</pre>",
            "<i>Cncl = labels printed for orders now cancelled</i>"]
    return out


def shadow_put(rec, key: str, make) -> None:
    """Record `make()` for the Rust shadow (rust/docs/shadows.md); a failure only turns recording off."""
    if not rec.on:
        return
    try:
        rec.put(key, make())
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Shadow: %s not recorded (%s); recording off", key, exc)
        rec.on = False


def run(args) -> int:
    rec = rust_shadow.start("labels")
    try:
        return _run(args, rec)
    finally:
        rec.save()


def _run(args, rec: rust_shadow.Recorder) -> int:
    """The run; `rec` keeps what the Rust shadow redoes from the ERP's prints and OMSGuru's order lines: the
    windows asked, the first print per AWB, the three lists, the packer counts and the report."""
    now = datetime.now()
    today = now.date()
    since = datetime.combine(today - timedelta(days=1), datetime.min.time())   # yesterday and today
    rts_from = today - timedelta(days=int(num("LABEL_RTS_DAYS", 3)))
    window = today - timedelta(days=int(num("LABEL_ERP_DAYS", 5)))
    shadow_put(rec, "now", lambda: now)
    shadow_put(rec, "settings", lambda: {k: int(num(k, d)) for k, d in
                                         (("LABEL_RTS_DAYS", 3), ("LABEL_ERP_DAYS", 5), ("LABEL_ORDER_DAYS", 12))})
    erp = Erp.from_env()
    erp.login()
    where = [("TRANS_DATE", ">=", f"{window:%Y-%m-%d}T00:00:00")]
    rows = erp.report(DISPATCH_REPORT, DISPATCH_HEADERS, where=where)
    shadow_put(rec, "erp_where", lambda: where)
    shadow_put(rec, "erp_rows", lambda: [{k: r.get(k) for k in ("Order ID", "Created On", "Created By")} for r in rows])
    prints = first_prints(rows)
    shadow_put(rec, "first_prints", lambda: {k: r.get("Created On") for k, r in prints.items()})
    client = clients.omsguru()
    days = [today - timedelta(days=i) for i in range(int(num("LABEL_ORDER_DAYS", 12)))]
    lines, names = order_lines(client, days)
    shadow_put(rec, "order_days", lambda: days)
    shadow_put(rec, "lines", lambda: [{k: line.get(k) for k in ("channel", "status", "awb", "day", "ordered")}
                                      for line in lines])
    shadow_put(rec, "names", lambda: rust_shadow.pairs(names))
    shadow_put(rec, "channel_config", _names_config)
    res = check(prints, lines, since, rts_from)
    log.info("Labels: %d prints since %s, %d matched, %d cancelled, %d not RTS, %d RTS without label",
             res["recent"], since, res["matched"], len(res["cancelled"]), len(res["not_rts"]), len(res["no_label"]))
    report = message(res, names, now, since, rts_from)
    shadow_put(rec, "counts", lambda: {"recent": res["recent"], "matched": res["matched"],
                                       "cancelled": [line["awb"] for _, line in res["cancelled"]],
                                       "not_rts": [line["awb"] for _, line in res["not_rts"]],
                                       "no_label": [line["awb"] for line in res["no_label"]],
                                       "packers": rust_shadow.pairs(dict(res["packers"].most_common())),
                                       "packer_cancel": dict(res["packer_cancel"])})
    shadow_put(rec, "report", lambda: [{"title": b.title, "lines": b.lines, "rows": b.rows, "sheet": b.sheet}
                                       if isinstance(b, telegram.Listing) else b for b in report])
    shadow_put(rec, "text", lambda: telegram.render(report, inline=telegram.fits(report)))
    telegram.send_report(report, "Label_check", dry=args.no_telegram)
    return 0


def _names_config() -> dict:
    """How channel_line names a channel ([channels] strip_prefix and names of the seller's config)."""
    from ultron.core import config
    cfg = config.get()
    return {"strip_prefix": list(cfg.channel_prefixes), "names": rust_shadow.pairs(cfg.channel_names)}


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py labels", description="ERP label prints against OMSGuru")
    p.add_argument("--no-telegram", action="store_true", help="print the check instead of sending it")
    return run_bot("Label check", p, run, argv)
