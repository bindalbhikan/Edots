"""Flipkart calculator workbook: TP -> SP, SP -> TP and the fee parameters, per brand and category.

Flipkart's settlement for a selling price (SP), as its own calculator gives it (checked 14 Nov 2026):

    seller price  s = SP - customer logistics fee (CLF, by price slab)
    commission      = s x commission %      (by brand + category + price slab: FashFun 14% flat,
                                             All About You / Dressberry slab rates, e.g. 3% at 400)
    fees            = commission + fixed fee (Rs 10, Rs 20 above 1,500) + collection + shipping
    settlement      = s - fees x 1.18 (GST) - s / (1 + product GST) x 0.6% (TCS 0.5% + TDS 0.1%)

Each brand, category and fulfilment profile is priced with a representative package. SP and
payout use Flipkart's national split at every whole-rupee price from 100 to 3,000. A mixed
listing's overall settlement can blend its FBF and NON_FBF orders.

Laid out like the owner's Myntra calculator (PRICING/MYNTRA CAL V2): Summary, TP TO SP (every FSN
of the Final TP file: P / F / C / L / S blocks per price slot, SP, the forward check, Flipkart's
exact SP), SP TO TP (every live listing), Parameter (CLF), Parameter1 (Commission, Fixed_Fee),
Parameter Rate Card (Flipkart's rate card), _Calc_Config (Price_Slots, Price_Thresholds).
Written to Drive AGENT WORK > FLIPKART > CALCULATOR as "Flipkart Calculator.xlsx". Reads only.
"""
from __future__ import annotations

import argparse
import logging
from concurrent.futures import ThreadPoolExecutor
from collections import defaultdict
from datetime import datetime
from pathlib import Path

import xlsxwriter

from ..core import telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..portals.flipkart import FlipkartClient
from .pipeline import fetch_target_file, read_targets
from ..core import clients, rust_shadow

log = logging.getLogger("bindal.flipkart_calc")

LOW, HIGH = 100, 3000      # prices scanned
GST_ON_FEES = 0.18
TCS_TDS = 0.006                      # TCS 0.5% + TDS 0.1% of the taxable value
FOLDER = ("FLIPKART", "CALCULATOR")
NAME = "Flipkart Calculator.xlsx"
PARAMS = ("clf", "rate", "fixed", "collection", "shipping", "gst")


def package(x: dict) -> tuple:
    """(weight kg, length, breadth, height cm) of a listing's first package."""
    pk = next(iter((x.get("packages") or {}).values()), {}) or {}
    return tuple(pk.get(k) for k in ("weight", "length", "breadth", "height"))


def group_key(brand, vertical, pack):
    dimensions = ",".join("" if v is None else format(float(v), ".15g") for v in pack)
    return f"{(brand or '').strip()}-{(vertical or '').strip()}|{dimensions}"


def point(ans: dict, profile: str) -> dict | None:
    """The fee parameters of one calculator answer (national split for the selected fulfilment profile)."""
    sp, s = ans.get("selling_price"), ans.get("seller_price")
    zone = next((z for z in ans.get("zone_level_splits") or [] if z.get("fulfilment_type") == profile), None)
    if not sp or s is None or not zone or (zone.get("national") or {}).get("settlement_value") is None:
        return None
    sc = zone["settlement_calculator"]
    fee = {f["feeKey"]: float(f["nationalValue"]) for f in sc.get("feeGroups") or []}
    tcs = float((sc.get("tcs") or {}).get("national") or 0)
    gst = 0.05
    if tcs >= 1:                     # taxable value = s / (1 + gst); TCS is 0.5% of it
        gst = min((0.05, 0.12, 0.18), key=lambda g: abs(s / (tcs / 0.005) - 1 - g))
    rate = round(fee.get("platform_fee", 0) / s * 100, 1) / 100 if s else 0.0
    return {"sp": int(sp), "clf": int(ans.get("customer_logistics_fee") or 0), "rate": rate,
            "fixed": sum(v for k, v in fee.items() if k not in ("platform_fee", "payment_fee", "forward_shipping_fee")), "collection": fee.get("payment_fee", 0.0),
            "shipping": fee.get("forward_shipping_fee", 0.0), "gst": gst,
            "settlement": int(zone["national"]["settlement_value"])}


def settlement(sp: float, p: dict) -> int:
    """Compare the fee breakdown with the quoted payout, including fee and tax rounding."""
    s = sp - p["clf"]
    fees = s * p["rate"] + p["fixed"] + p["collection"] + p["shipping"]
    return int(round(s - fees * (1 + GST_ON_FEES) - s / (1 + p["gst"]) * TCS_TDS))


def profile_quotes(client: FlipkartClient, tier, groups, raw: dict | None = None):
    """For each package group, find a listing that returns the profile and read its whole-rupee quotes. `raw` (the
    Rust shadow) gets the calculator's own answers at every 100 rupees: key -> {sp: answer}."""
    samples = {}
    for key, listings in sorted(groups.items()):
        profile = key.rsplit("|", 1)[1]
        # Dual-profile listings do not necessarily return both splits. Probe before selecting.
        candidates = sorted(listings, key=lambda x: x.get("mrp") or 0, reverse=True)
        for offset in range(0, len(candidates), 50):
            batch = candidates[offset:offset + 50]
            answers = client.calculator([{"listing_id": x["listing_id"], "selling_price": 500}
                                         for x in batch], tier)
            sample = next((x for x in batch if point(answers.get(x["listing_id"]) or {}, profile)), None)
            if sample:
                samples[key] = sample
                break
        if key not in samples:
            log.warning("%s unavailable: Flipkart returned no national split", key)

    ids = sorted({x["listing_id"] for x in samples.values()})
    quotes = {k: {} for k in samples}

    def read(sp):
        answers = client.calculator([{"listing_id": lid, "selling_price": sp} for lid in ids], tier)
        results = {}
        for k, sample in samples.items():
            if raw is not None and sp % 100 == 0:
                raw.setdefault(k, {})[sp] = answers.get(sample["listing_id"])
            answer = point(answers.get(sample["listing_id"]) or {}, k.rsplit("|", 1)[1])
            if answer and answer["sp"] == sp:
                results[k] = answer
        return sp, results

    with ThreadPoolExecutor(max_workers=4) as pool:
        for sp, results in pool.map(read, range(LOW, HIGH + 1)):
            for key, answer in results.items():
                quotes[key][sp] = answer
            if sp % 500 == 0:
                log.info("Read profile quotes through SP %d", sp)
    return samples, quotes


def fee_slabs(points):
    rows = []
    for sp, values in sorted(points.items()):
        if not rows or any(rows[-1][k] != values[k] for k in PARAMS):
            if rows:
                rows[-1]["to"] = sp - 1
            rows.append({"from": sp if rows else 0, "to": HIGH, **{k: values[k] for k in PARAMS}})
    if rows:
        rows[-1]["to"] = 99999
    return rows


def reverse_prices(payouts):
    """Lowest quoted SP reaching each whole-rupee TP, including across downward fee jumps."""
    prices = []
    for sp, payout in sorted(payouts.items()):
        if payout >= len(prices):
            prices.extend([sp] * (payout + 1 - len(prices)))
    return prices


QUOTE = ("sp", "clf", "rate", "fixed", "collection", "shipping", "gst", "settlement")
LISTING = ("listing_id", "product_id", "sku_id", "brand", "vertical", "mrp", "ssp", "esp", "service_profile")


def record(shadow, tier, listings, samples, quotes, raw, targets, exact, params, checks, tp_rows, sp_rows, info,
           omitted, started, link, text) -> None:
    """The Rust shadow (rust/docs/shadows.md): the listings, the calculator's quotes (parsed, and its own answers at
    every 100 rupees), the Final TP targets with Flipkart's reverse prices, and the tables and message made."""
    if not shadow.on:
        return
    try:
        def table(rows: list[dict]) -> dict:
            cols = list(rows[0]) if rows else []
            return {"columns": cols, "rows": [[r.get(c) for c in cols] for r in rows]}
        shadow.put("calc", {
            "tier": tier, "started": started, "link": link, "text": text, "omitted": omitted,
            "listings": [{**{k: x.get(k) for k in LISTING}, "package": list(package(x))} for x in listings],
            "samples": rust_shadow.pairs({k: v["listing_id"] for k, v in samples.items()}),
            "quotes": rust_shadow.pairs({k: [[p[c] for c in QUOTE] for _, p in sorted(v.items())]
                                         for k, v in quotes.items()}),
            "raw": rust_shadow.pairs({k: [[sp, a] for sp, a in sorted(v.items())] for k, v in sorted(raw.items())}),
            "targets": rust_shadow.pairs(targets),
            "exact": {lid: {"selling_price": a.get("selling_price"), "settlement_status": a.get("settlement_status")}
                      for lid, a in exact.items() if isinstance(a, dict)},
            "params": table(params), "checks": rust_shadow.pairs(checks), "tp_rows": table(tp_rows),
            "sp_rows": table(sp_rows),
            "info": rust_shadow.pairs({k: {"brand": v["brand"], "category": v["category"], "listings": v["listings"],
                                           "package": v["package"]} for k, v in info.items()})})
    except Exception as exc:  # noqa: BLE001 - recording never stops the run
        log.warning("Flipkart calculator shadow not recorded: %s", exc)
    shadow.save()


def run(args) -> int:
    shadow = rust_shadow.start("flipkart-calc")   # Rust shadow of the slabs, tables and message (rust/docs/shadows.md)
    started = datetime.now()
    client = clients.flipkart()
    tier = client.tier()
    listings = client.listings("ACTIVE")
    groups: dict[str, list[dict]] = defaultdict(list)
    for x in listings:
        for profile in ("NON_FBF", "FBF"):
            if x.get("service_profile") in (profile, "FBF_AND_NON_FBF"):
                groups[group_key(x.get("brand"), x.get("vertical"), package(x)) + "|" + profile].append(x)

    params, rate_cards, checks, info = [], [], {}, {}
    raw: dict | None = {} if shadow.on else None
    samples, quotes = profile_quotes(client, tier, groups, raw)
    for key, sample in samples.items():
        profile = key.rsplit("|", 1)[1]
        points = quotes[key]
        if not points:
            log.warning("%s unavailable: no quoted prices", key)
            continue
        common = package(sample)
        table = fee_slabs(points)
        checks[key] = len(points), sum(settlement(sp, p) == p["settlement"] for sp, p in points.items())
        brand, vertical = sample.get("brand") or "", sample.get("vertical") or ""
        info[key] = {"brand": brand, "category": vertical, "listings": len(groups[key]),
                     "payouts": {sp: p["settlement"] for sp, p in points.items()},
                     "package": "{} kg, {}x{}x{}".format(*common)}
        for r in table:
            params.append({"Key": key, "Brand": brand, "Category": vertical, "SP from": r["from"], "SP to": r["to"],
                           "CLF": r["clf"], "Commission %": r["rate"], "Fixed fee": r["fixed"],
                           "Collection fee": r["collection"], "Shipping fee": r["shipping"], "Product GST %": r["gst"],
                           "Package (kg, cm)": "{} kg, {}x{}x{}".format(*common)})
        log.info("%s: %d slabs, fee breakdown matches payout at %d of %d prices", key, len(table), checks[key][1], checks[key][0])
        try:
            rc = client.rate_card(sample["product_id"], tier, profile)
            for part, v in rc.items():
                for slab in ((v or {}).get("slabs") or {}).get("asp") or []:
                    ap = slab.get("agreementParameters") or {}
                    rate_cards.append({"Key": key, "Fee": (v or {}).get("displayName") or part,
                                       "Price from": slab.get("start"), "Price to": slab.get("end"),
                                       "Rate / fee": ap.get("fixedRate") or ap.get("prepaid") or ap.get("localFee")})
        except Exception as exc:  # noqa: BLE001 - the rate card is extra; the slab table is what counts
            log.warning("Rate card of %s not read: %s", key, exc)

    if any(k.endswith("|FBF") for k in groups) and not any(k.endswith("|FBF") for k in info):
        raise ValueError("No verified FBF quotes available. The existing Drive workbook was preserved.")

    # TP TO SP: every FSN of the Final TP file, with Flipkart's exact price for its TP
    tp_rows = []
    path = Path(args.file) if args.file else fetch_target_file()
    targets = read_targets(path)
    if not targets:
        raise ValueError("Final TP workbook contains no usable targets")
    by_fsn = defaultdict(list)
    for x in listings:
        by_fsn[str(x.get("product_id") or "").upper()].append(x)
    want = [(x, tp) for fsn, tp in targets.items() for x in by_fsn.get(fsn, [])]
    exact = client.calculator([{"listing_id": x["listing_id"], "type": "reverse", "settlement_value": tp}
                               for x, tp in want], tier) if want else {}
    for x, tp in want:
        a = exact.get(x["listing_id"]) or {}
        tp_rows.append({"Profile": x.get("service_profile"), "Package": package(x), "FSN": x["product_id"], "SKU": x["sku_id"], "Brand": x.get("brand"), "Category": x.get("vertical"),
                        "MRP": x.get("mrp"), "Final TP": tp, "SP by Flipkart": a.get("selling_price") or None,
                        "Flipkart status": a.get("settlement_status"), "Current SP": x.get("ssp"),
                        "Current settlement": x.get("esp")})
    sp_rows = [{"Profile": x.get("service_profile"), "Package": package(x), "FSN": x["product_id"], "SKU": x["sku_id"], "Brand": x.get("brand"), "Category": x.get("vertical"),
                "MRP": x.get("mrp"), "Current SP": x.get("ssp"), "Settlement by Flipkart": x.get("esp")}
               for x in sorted(listings, key=lambda x: (x.get("brand") or "", x.get("vertical") or "", x["sku_id"]))]

    reverse = {k: reverse_prices(v["payouts"]) for k, v in info.items()}
    omitted = sorted(set(groups) - set(info))
    same = near = known = 0
    for t in tp_rows:
        profile = t["Profile"]
        key = group_key(t["Brand"], t["Category"], t["Package"]) + "|" + str(profile)
        if t["SP by Flipkart"] and key in reverse:
            tp = t["Final TP"]
            if not 0 < tp < len(reverse[key]):
                continue
            known += 1
            sp = reverse[key][tp]
            d = abs(sp - t["SP by Flipkart"])
            same += d == 0
            near += d <= 1
    # 14 Nov: Flipkart's reverse calculator is itself off by Rs 1 at times (TP 417 -> SP 548, but its
    # forward calculator gives 416 at 548 and 417 at 549): a Rs 1 difference is Flipkart's rounding
    log.info("TP TO SP: formula SP = Flipkart SP for %d, within Rs 1 for %d of %d listings", same, near, known)
    checks["_tp_to_sp"] = (known, same)
    checks["_tp_to_sp_1"] = (known, near)
    out = output_dir("flipkart-calc") / NAME
    write_workbook(out, started, tier, params, rate_cards, checks, tp_rows, sp_rows, info)
    link = ""
    if not args.no_upload:
        link = upload(out)
    total = sum(n for k, (n, _) in checks.items() if not k.startswith("_"))
    good = sum(ok for k, (_, ok) in checks.items() if not k.startswith("_"))
    msg = [f"🧮 <b>Flipkart calculator · {started:%d %b}</b>",
           f"{len(info)} brand/category/package profiles, {len(params)} price slabs (tier {telegram.esc(tier)})",
           f"{total:,} national payout quotes. Fee breakdown matches after rounding at {good:,} prices.",
           f"TP TO SP: {len(tp_rows):,} listings; formula SP = Flipkart's reverse SP for {same:,}, within Rs 1 for "
           f"{near:,} of {known:,} (Flipkart's reverse is itself Rs 1 off at times)",
           f"SP TO TP: {len(sp_rows):,} listings",
           *(["Unavailable: " + telegram.esc(", ".join(omitted))] if omitted else []),
           *([f'<a href="{link}">Flipkart Calculator.xlsx</a>'] if link else [])]
    text = "\n".join(msg)
    record(shadow, tier, listings, samples, quotes, raw or {}, targets, exact, params, checks, tp_rows, sp_rows, info,
           omitted, started, link, text)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
    return 0


def upload(path: Path) -> str:
    from ..core.drive import DriveFile, agent_folder
    folder = agent_folder()
    for name in FOLDER:
        folder = folder.subfolder(name, create=True)
    fid = folder.put(path, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
    return DriveFile(fid).url


def slots_of(params: list[dict]) -> list[dict]:
    """The price slots shared by every Brand-Category (the Myntra calculator's P01..P30): every slab
    end of any group starts a new slot, so within a slot every group's fees are constant."""
    ends = sorted({int(p["SP to"]) for p in params if p["SP to"] < 99999})
    out, start = [], 0
    for e in ends:
        out.append({"start": start, "end": e, "label": e, "threshold": e + 1})
        start = e + 1
    out.append({"start": start, "end": 99999, "label": f"{start}+", "threshold": 1e99})
    return out


def write_workbook(out: Path, started, tier, params, rate_cards, checks, tp_rows, sp_rows, info) -> None:
    """The workbook, laid out like the owner's Myntra calculator (PRICING/MYNTRA CAL V2): Summary,
    TP TO SP (P / F / C / L / S slot blocks, SP, then the forward check), SP TO TP, Parameter (CLF),
    Parameter1 (Commission, Fixed_Fee), _Calc_Config (Price_Slots, Price_Thresholds, Slot_Starts)."""
    from xlsxwriter.utility import xl_col_to_name as col

    slots = slots_of(params)
    n = len(slots)
    keys = sorted({p["Key"] for p in params})
    by_key = defaultdict(list)
    for p in params:
        by_key[p["Key"]].append(p)

    def at(key: str, sp: int) -> dict:
        return next(p for p in by_key[key] if p["SP from"] <= sp <= p["SP to"])

    if not keys:
        raise ValueError("No verified fulfilment rates available for the calculator")

    wb = xlsxwriter.Workbook(str(out))
    bold = wb.add_format({"bold": True})
    title = wb.add_format({"bold": True, "font_size": 14})
    head = wb.add_format({"bold": True, "bg_color": "#DDEBF7", "border": 1, "text_wrap": True, "valign": "top"})
    inp = wb.add_format({"bg_color": "#FFF2CC"})
    pct = wb.add_format({"num_format": "0.0%"})
    _num0 = wb.add_format({"num_format": "#,##0"})
    num2 = wb.add_format({"num_format": "#,##0.00"})
    sheets = {name: wb.add_worksheet(name) for name in
              ("Summary", "TP TO SP", "SP TO TP", "Parameter", "Parameter1", "Parameter Rate Card", "_Calc_Config")}

    # Keep quotes from each national split. An absent quote stays blank in both directions.
    quotes_ws = wb.add_worksheet("_Profile_Quotes")
    quotes_ws.hide()
    reverse_by_key = {k: reverse_prices(info[k]["payouts"]) for k in keys}
    for i, key in enumerate(keys):
        payouts = info[key]["payouts"]
        quotes_ws.write(i, 0, key)
        quotes_ws.write_row(i, 1, [payouts.get(sp) for sp in range(LOW, HIGH + 1)])
        quotes_ws.write_row(len(keys) + i, 1, reverse_by_key[key])
    wb.define_name("Profile_Keys", f"=_Profile_Quotes!$A$1:$A${len(keys)}")
    wb.define_name("Profile_Payouts", f"=_Profile_Quotes!$B$1:${col(HIGH - LOW + 1)}${len(keys)}")
    wb.define_name("Profile_Prices", f"=_Profile_Quotes!$B${len(keys) + 1}:${col(HIGH + 1)}${2 * len(keys)}")

    def quote_formula(key, valid, value, reverse=False):
        rates, low = ("Profile_Prices", 0) if reverse else ("Profile_Payouts", LOW)
        lookup = f"INDEX({rates},MATCH({key},Profile_Keys,0),{value}-{low}+1)"
        return (f'=IFERROR(IF(AND({valid},ISNUMBER({value}),{value}=INT({value}),'
                f'{value}>={max(1, low)},{value}<={HIGH}),IF(ISNUMBER({lookup}),{lookup},""),""),"")')

    # _Calc_Config: slot numbers, price points, thresholds (price < threshold), slot starts
    ws = sheets["_Calc_Config"]
    ws.write_row(0, 0, ["Slot", *range(1, n + 1)], bold)
    ws.write(1, 0, "Price Point", bold)
    ws.write(2, 0, "Threshold", bold)
    ws.write(3, 0, "Slot start", bold)
    for i, s in enumerate(slots, start=1):
        ws.write(1, i, s["label"])
        ws.write(2, i, s["threshold"])
        ws.write(3, i, s["start"])
    last = col(n)
    wb.define_name("Price_Slots", f"=_Calc_Config!$B$2:${last}$2")
    wb.define_name("Price_Thresholds", f"=_Calc_Config!$B$3:${last}$3")
    wb.define_name("Slot_Starts", f"=_Calc_Config!$B$4:${last}$4")

    # Parameter: constants + CLF (customer logistics fee) by Brand-Category and slot
    ws = sheets["Parameter"]
    ws.write(0, 0, "TDS_TCS", bold)
    ws.write(0, 1, TCS_TDS / 1.05)
    ws.write(0, 2, "TCS 0.5% + TDS 0.1% of the taxable value (seller price / 1.05, product GST 5%)")
    ws.write(1, 0, "GST_On_Charges", bold)
    ws.write(1, 1, GST_ON_FEES)
    ws.write(1, 2, "GST on commission and fees")
    wb.define_name("TDS_TCS", "=Parameter!$B$1")
    wb.define_name("GST_On_Charges", "=Parameter!$B$2")
    ws.write(3, 0, "Customer logistics fee (CLF, Rs) by price slot: seller price = SP - CLF", bold)
    hdr = ["Brand", "Category", "Vlookup", "Package (kg, cm)", *[s["label"] for s in slots]]
    ws.write_row(4, 0, hdr, head)
    for r, k in enumerate(keys, start=5):
        ws.write_row(r, 0, [info[k]["brand"], info[k]["category"], k, info[k]["package"]])
        ws.write_row(r, 4, [at(k, s["start"])["CLF"] for s in slots])
    r1, r2 = 6, len(keys) + 5
    wb.define_name("CLF_Keys", f"=Parameter!$C${r1}:$C${r2}")
    wb.define_name("CLF_Rates", f"=Parameter!$E${r1}:${col(3 + n)}${r2}")
    ws.set_column(0, 1, 16)
    ws.set_column(2, 2, 28)
    ws.set_column(3, 3, 20)

    # Fixed_Fee holds all non-commission fees, including FBF pick and pack.
    ws = sheets["Parameter1"]
    hdr = ["Brand", "Category", "Vlookup", *[s["label"] for s in slots]]
    ws.write_row(0, 0, hdr, head)
    for r, k in enumerate(keys, start=1):
        ws.write_row(r, 0, [info[k]["brand"], info[k]["category"], k])
        for i, s in enumerate(slots):
            ws.write(r, 3 + i, at(k, s["start"])["Commission %"], pct)
    c1, c2 = 2, len(keys) + 1
    wb.define_name("Commission_Keys", f"=Parameter1!$C${c1}:$C${c2}")
    wb.define_name("Commission_Rates", f"=Parameter1!$D${c1}:${col(2 + n)}${c2}")
    f0 = len(keys) + 3                       # Fixed_Fee header row (0-based)
    ws.write(f0 - 1, 0, "Non-commission fees (Rs, including collection, shipping and FBF pick and pack)", bold)
    ws.write_row(f0, 0, hdr, head)
    for r, k in enumerate(keys, start=f0 + 1):
        ws.write_row(r, 0, [info[k]["brand"], info[k]["category"], k])
        for i, s in enumerate(slots):
            p = at(k, s["start"])
            ws.write(r, 3 + i, p["Fixed fee"] + p["Collection fee"] + p["Shipping fee"])
    wb.define_name("Fixed_Fee_Keys", f"=Parameter1!$C${f0 + 2}:$C${f0 + 1 + len(keys)}")
    wb.define_name("Fixed_Fee_Rates", f"=Parameter1!$D${f0 + 2}:${col(2 + n)}${f0 + 1 + len(keys)}")
    ws.set_column(0, 1, 16)
    ws.set_column(2, 2, 28)

    def fulfilment_cell(ws, row, column, listing):
        base = group_key(listing["Brand"], listing["Category"], listing["Package"])
        available = [mode for mode in ("NON_FBF", "FBF")
                     if base + "|" + mode in info]
        selected = listing["Profile"]
        if selected == "FBF_AND_NON_FBF":
            selected = next(iter(available), None)
        ws.write(row, column, selected if selected in available else "Unavailable", inp)
        if available:
            ws.data_validation(row, column, row, column, {"validate": "list", "source": available})
        # Guard even pasted values, which can bypass Excel list validation.
        cell = f"{col(column)}{row + 1}"
        valid = ",".join(f'{cell}="{mode}"' for mode in available)
        key = base + "|" + selected if selected in available else None
        quoted_base = base.replace('"', '""')
        expression = f'"{quoted_base}|"&{cell}'
        return (f"OR({valid})" if valid else "FALSE"), key, expression

    def fee_formula(ws, r, c, formula, payout, fmt=None):
        ws.write_formula(r, c, f'=IF(ISNUMBER({payout}),{formula[1:]},"")', fmt, "")

    # TP TO SP: TP, then per slot P (price point), F (fixed fee x 1.18), C (commission x 1.18),
    # L (CLF), S (SP for the TP in that slot); SP = the first slot whose S lies in it; then the check
    ws = sheets["TP TO SP"]
    ids = ["FSN", "Brand", "Category", "SKU", "TP", "Brand-Category", "Fulfilment"]
    blocks = {b: [f"{b}{i:02d}" for i in range(1, n + 1)] for b in "PFCLS"}
    tail = ["SP", "Sell Price", "Slab Slot", "Slab Price Point", "CLF", "Seller Price", "Comm %", "Comm",
            "Fixed Fee", "GST on Charges", "TDS_TCS", "Payout", "OG TP", "DELTA", "SP by Flipkart",
            "Flipkart Status", "Current SP", "Current Settlement", "MRP", "Discount %", "REMARK"]
    cols = ids + blocks["P"] + blocks["F"] + blocks["C"] + blocks["L"] + blocks["S"] + tail
    ci = {c: i for i, c in enumerate(cols)}
    L = lambda name: col(ci[name])  # noqa: E731
    rows = len(tp_rows)
    ws.write_row(0, 0, cols, head)
    for r, t in enumerate(tp_rows, start=1):
        x = r + 1
        key = f"$F{x}"
        payout = f'{L("Payout")}{x}'
        ws.write_row(r, 0, [t["FSN"], t["Brand"], t["Category"], t["SKU"], t["Final TP"]])
        valid, default_key, expression = fulfilment_cell(ws, r, 6, t)
        prices = reverse_by_key.get(default_key, [])
        tp = t["Final TP"]
        initial_sp = prices[tp] if isinstance(tp, int) and 0 < tp < len(prices) else ""
        initial_payout = info[default_key]["payouts"][initial_sp] if initial_sp != "" else ""
        ws.write_formula(r, 5, f'=IF({valid},{expression},"")')
        for k in range(1, n + 1):
            p = L(f"P{k:02d}")
            ws.write_formula(r, ci[f"P{k:02d}"], f'=IFERROR(INDEX(Price_Slots,1,{k}),"")')
            fee_formula(ws, r, ci[f"F{k:02d}"], f'=IF({p}{x}="","",IFERROR(INDEX(Fixed_Fee_Rates,MATCH({key},Fixed_Fee_Keys,0),{k})*(1+GST_On_Charges),0))', payout)
            fee_formula(ws, r, ci[f"C{k:02d}"], f'=IF({p}{x}="","",IFERROR(INDEX(Commission_Rates,MATCH({key},Commission_Keys,0),{k})*(1+GST_On_Charges),0))', payout)
            fee_formula(ws, r, ci[f"L{k:02d}"], f'=IF({p}{x}="","",IFERROR(INDEX(CLF_Rates,MATCH({key},CLF_Keys,0),{k}),0))', payout)
            sp = f'{L("SP")}{x}'
            ws.write_formula(r, ci[f"S{k:02d}"], f'=IF(AND(ISNUMBER({sp}),{sp}>=INDEX(Slot_Starts,1,{k}),'
                             f'{sp}<INDEX(Price_Thresholds,1,{k})),{sp},"")')
        ws.write_formula(r, ci["SP"], quote_formula(key, valid, f"E{x}", reverse=True), None, initial_sp)
        sell, slot, clf_, seller = (f"{L(c)}{x}" for c in ("Sell Price", "Slab Slot", "CLF", "Seller Price"))
        comm, fix, gst, tds = (f"{L(c)}{x}" for c in ("Comm", "Fixed Fee", "GST on Charges", "TDS_TCS"))
        ws.write_formula(r, ci["Sell Price"], f'=IF({L("SP")}{x}="","",{L("SP")}{x})')
        fee_formula(ws, r, ci["Slab Slot"], f'=IFERROR(MATCH(1,INDEX(({sell}<Price_Thresholds)*(Price_Slots<>""),0),0),"")', payout)
        fee_formula(ws, r, ci["Slab Price Point"], f'=IFERROR(INDEX(Price_Slots,1,{slot}),"")', payout)
        fee_formula(ws, r, ci["CLF"], f"=IFERROR(INDEX(CLF_Rates,MATCH({key},CLF_Keys,0),{slot}),0)", payout)
        fee_formula(ws, r, ci["Seller Price"], f'=IFERROR({sell}-{clf_},"")', payout)
        fee_formula(ws, r, ci["Comm %"], f"=IFERROR(INDEX(Commission_Rates,MATCH({key},Commission_Keys,0),{slot}),0)", payout, pct)
        fee_formula(ws, r, ci["Comm"], f'=IFERROR({seller}*{L("Comm %")}{x},"")', payout, num2)
        fee_formula(ws, r, ci["Fixed Fee"], f"=IFERROR(INDEX(Fixed_Fee_Rates,MATCH({key},Fixed_Fee_Keys,0),{slot}),0)", payout)
        fee_formula(ws, r, ci["GST on Charges"], f'=IFERROR(({comm}+{fix})*GST_On_Charges,"")', payout, num2)
        fee_formula(ws, r, ci["TDS_TCS"], f'=IFERROR({seller}*TDS_TCS,"")', payout, num2)
        ws.write_formula(r, ci["Payout"], quote_formula(key, valid, sell), None, initial_payout)
        ws.write_formula(r, ci["OG TP"], f"=E{x}")
        ws.write_formula(r, ci["DELTA"], f'=IF({sell}="","",{L("Payout")}{x}-{L("OG TP")}{x})')
        ws.write_row(r, ci["SP by Flipkart"], [t["SP by Flipkart"], t["Flipkart status"], t["Current SP"],
                                               t["Current settlement"], t["MRP"]])
        fk, mrp = f"{L('SP by Flipkart')}{x}", f"{L('MRP')}{x}"
        ws.write_formula(r, ci["Discount %"], f'=IF(OR({sell}="",N({mrp})=0),"",1-{sell}/{mrp})', pct)
        ws.write_formula(r, ci["REMARK"],
                         f'=IF({sell}="","Profile or price unavailable",IF({payout}>E{x},"Lowest quoted SP pays above TP",IF(OR(G{x}<>"{t["Profile"]}",E{x}<>{t["Final TP"]}),"Listing reference uses the original TP and profile",IF(AND({fk}<>"",ABS(N({fk})-{sell})=1),"Flipkart reverse SP Rs 1 off (its rounding)",'
                         f'IF(AND({fk}<>"",{fk}<>{sell}),"Flipkart SP differs (package / slab)",'
                         f'IF({fk}="","No listing reverse quote",IF({sell}<109,"below Rs 109",'
                         f'IF(N({mrp})>0,IF(1-{sell}/{mrp}>0.9,"over 90% discount",""),""))))))))')
    ws.add_table(0, 0, max(rows, 1), len(cols) - 1, {"name": "Table5", "header_row": True, "autofilter": True,
                                                     "style": "Table Style Light 9",
                                                     "columns": [{"header": c} for c in cols]})
    ws.set_column(6, 6, 14)
    ws.freeze_panes(1, 7)
    ws.set_column(0, 3, 16)
    ws.set_column(ci["P01"], ci[f"S{n:02d}"], 7)
    ws.set_column(ci["SP"], len(cols) - 1, 11)
    ws.set_column(ci["REMARK"], ci["REMARK"], 30)

    # SP TO TP: every live listing; Sell Price is yours to change (yellow), Payout is the settlement
    ws = sheets["SP TO TP"]
    cols = ["FSN", "Brand", "Category", "SKU", "Fulfilment", "MRP", "Sell Price", "Slab Slot", "Slab Price Point",
            "CLF", "Seller Price", "Comm %", "Comm", "Fixed Fee", "GST on Charges", "TDS_TCS", "Payout",
            "Settlement by Flipkart", "Delta", "TP", "Remark"]
    ci = {c: i for i, c in enumerate(cols)}
    ws.write_row(0, 0, cols, head)
    tp_of = {t["FSN"]: t["Final TP"] for t in tp_rows}
    for r, s in enumerate(sp_rows, start=1):
        x = r + 1
        ws.write_row(r, 0, [s["FSN"], s["Brand"], s["Category"], s["SKU"]])
        valid, default_key, key = fulfilment_cell(ws, r, 4, s)
        initial_payout = info.get(default_key, {}).get("payouts", {}).get(s["Current SP"], "")
        ws.write(r, 5, s["MRP"])
        ws.write(r, 6, s["Current SP"], inp)
        fee_formula(ws, r, ci["Slab Slot"], f'=IFERROR(MATCH(1,INDEX((G{x}<Price_Thresholds)*(Price_Slots<>""),0),0),"")', f"Q{x}")
        fee_formula(ws, r, ci["Slab Price Point"], f'=IFERROR(INDEX(Price_Slots,1,H{x}),"")', f"Q{x}")
        fee_formula(ws, r, ci["CLF"], f"=IFERROR(INDEX(CLF_Rates,MATCH({key},CLF_Keys,0),H{x}),0)", f"Q{x}")
        fee_formula(ws, r, ci["Seller Price"], f'=IFERROR(G{x}-J{x},"")', f"Q{x}")
        fee_formula(ws, r, ci["Comm %"], f"=IFERROR(INDEX(Commission_Rates,MATCH({key},Commission_Keys,0),H{x}),0)", f"Q{x}", pct)
        fee_formula(ws, r, ci["Comm"], f'=IFERROR(K{x}*L{x},"")', f"Q{x}", num2)
        fee_formula(ws, r, ci["Fixed Fee"], f"=IFERROR(INDEX(Fixed_Fee_Rates,MATCH({key},Fixed_Fee_Keys,0),H{x}),0)", f"Q{x}")
        fee_formula(ws, r, ci["GST on Charges"], f'=IFERROR((M{x}+N{x})*GST_On_Charges,"")', f"Q{x}", num2)
        fee_formula(ws, r, ci["TDS_TCS"], f'=IFERROR(K{x}*TDS_TCS,"")', f"Q{x}", num2)
        ws.write_formula(r, ci["Payout"], quote_formula(key, valid, f"G{x}"), None, initial_payout)
        ws.write(r, ci["Settlement by Flipkart"], s["Settlement by Flipkart"])
        current = s["Current SP"]
        if isinstance(current, (int, float)):
            ws.write_formula(r, ci["Delta"], f'=IF(OR(Q{x}="",R{x}="",G{x}<>{current},'
                             f'E{x}<>"{s["Profile"]}"),"",Q{x}-R{x})')
        tpv = tp_of.get(s["FSN"])
        if tpv is not None:
            ws.write(r, ci["TP"], tpv)
        ws.write_formula(r, ci["Remark"], f'=IF(Q{x}="","Profile or price unavailable",IF(T{x}="","",IF(Q{x}=T{x},"at TP",IF(Q{x}<T{x},"below TP","above TP"))))')
    ws.add_table(0, 0, max(len(sp_rows), 1), len(cols) - 1, {"name": "Table4", "style": "Table Style Light 9",
                                                             "columns": [{"header": c} for c in cols]})
    ws.freeze_panes(1, 0)
    ws.set_column(0, 4, 16)
    ws.set_column(5, len(cols) - 1, 11)

    # Parameter Rate Card: what Flipkart's rate card call shows (base rates, for reference)
    ws = sheets["Parameter Rate Card"]
    rc_cols = ["Key", "Fee", "Price from", "Price to", "Rate / fee"]
    ws.write_row(0, 0, rc_cols, head)
    for r, row in enumerate(rate_cards, start=1):
        ws.write_row(r, 0, [row.get(c) for c in rc_cols])
    ws.write(len(rate_cards) + 2, 0, "Flipkart's rate card shows the base commission; the commission charged "
             "(Parameter1) comes from Flipkart's own settlement calculator.")
    ws.set_column(0, 1, 28)
    ws.set_column(2, 4, 14)

    # Summary
    ws = sheets["Summary"]
    ws.write(0, 0, "Flipkart calculator", title)
    lines = [("Fulfilment", "Choose FBF or NON_FBF on each pricing sheet. Payout uses the national zone. Listing references can be blended."), ("Built", f"{started:%d %b %Y %H:%M}"), ("Seller tier", tier),
             ("Brand-category profiles", len(keys)), ("Price slots", n),
             ("Listings in TP TO SP / SP TO TP", f"{len(tp_rows):,} / {len(sp_rows):,}"),
             ("TP TO SP: formula SP = Flipkart's reverse SP", "{1:,} of {0:,} listings".format(*checks.get("_tp_to_sp", (0, 0)))),
             ("TP TO SP: within Rs 1 of it", "{1:,} of {0:,} listings".format(*checks.get("_tp_to_sp_1", (0, 0)))),
             ("Why Rs 1", "Flipkart's reverse calculator rounds its SP; its own forward calculator then pays Rs 1 "
              "less at times (TP 417: reverse SP 548 pays 416; 549 pays 417). The workbook's SP pays the TP."),
             ("", ""),
             ("How a settlement is made", "Seller price = SP - CLF. Payout = seller price - Comm - Fixed Fee - "
              "GST on Charges (18%) - TDS_TCS (0.6% of seller price / 1.05)."),
             ("Where the rates come from", "Flipkart's national settlement quotes at each whole-rupee SP from 100 to 3,000 for "
              "each available brand, category, package and fulfilment profile."),
             ("TP TO SP", "Type the TP. SP is the lowest quoted price reaching it. S01..Snn marks its slot. "
              "The listing-level reverse quote can include both profiles."),
             ("SP TO TP", "Type a Sell Price (yellow): Payout is the settlement.")]
    for i, (a, b) in enumerate(lines, start=2):
        ws.write(i, 0, a, bold)
        ws.write(i, 1, b)
    r0 = len(lines) + 4
    ws.write(r0 - 1, 0, "Brand-Categories", bold)
    shdr = ["Brand", "Category", "Listings", "Package (kg, cm)", "Commission % (low - high)", "CLF Rs (low - high)",
            "Fixed Fee Rs", "Prices checked", "Formula = Flipkart", "%"]
    ws.write_row(r0, 0, shdr, head)
    for i, k in enumerate(keys, start=r0 + 1):
        rows_k = by_key[k]
        cm = [p["Commission %"] for p in rows_k]
        cl = [p["CLF"] for p in rows_k]
        fx = sorted({p["Fixed fee"] + p["Collection fee"] + p["Shipping fee"] for p in rows_k})
        cnt, ok = checks.get(k, (0, 0))
        ws.write_row(i, 0, [info[k]["brand"], info[k]["category"] + " / " + k.rsplit("|", 1)[1], info[k]["listings"], info[k]["package"],
                            f"{min(cm):.0%} - {max(cm):.0%}", f"{min(cl)} - {max(cl)}",
                            " / ".join(f"{v:g}" for v in fx), cnt, ok])
        ws.write_formula(i, 9, f'=IF(H{i + 1}=0,"",I{i + 1}/H{i + 1})', pct)
    ws.set_column(0, 0, 30)
    ws.set_column(1, 1, 22)
    ws.set_column(2, 9, 16)
    ws.activate()
    wb.close()
    log.info("Written %s", out)


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py flipkart-calc", description="Flipkart TP / SP calculator workbook")
    p.add_argument("--file", help="the Final TP workbook (default: newest .xlsx in FLIPKART/PRICE UPDATE)")
    p.add_argument("--no-upload", action="store_true", help="keep the workbook in output/, do not put it on Drive")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    return run_bot("Flipkart calculator", p, run, argv)
