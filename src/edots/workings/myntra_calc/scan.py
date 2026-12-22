"""The owner's portal scanner (PRICING/MYNTRA CAL V2/tools/portal_scan_console.js) line for line, on the bot's portal
session instead of Chrome: the same calls, the same edge search, the same three files in the same format, which the
owner's calculator code (v2/) reads unchanged:

  portal_slabs_<seller>_<date>.txt     Brand x Category rate card: C / F / I / J by Sell Price excl GT, G by List Price
  portal_anchors_<seller>_<date>.txt   incentive anchors + TP (Transfer Price) events (Pricing > Recommendations)
  portal_check_<seller>_<date>.json    the portal's selling price for a grid of gross settlements, per scanned style

Read only. Numbers are written as JavaScript writes them (35, not 35.0), so a file is the one Chrome would save.
Also here: the rate card export (Rate Cards > Search: Commission / Fixed Fee / Seller Marketing sheets) in the layout
of the portal's own download, which v2/ reads as `rate_card_export_file`.
"""
from __future__ import annotations

import json
import logging
import re
import threading
import time
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta, timezone
from itertools import combinations
from pathlib import Path

from ..portals.myntra_pricing import PRICING, Pricing, Refused

log = logging.getLogger("bindal.myntra_calc.scan")

MIN_SP, MAX_SP, STEP, CHECK_STEP = 100, 2500, 50, 100    # the scanner's CFG
CONCURRENCY = 4
CHARGE_THREADS = 8
RETRY_STYLES, RETRY_WAIT = 5, 10      # a Brand x Category with no answer: other styles, seconds between
FULFILMENT = "PPMP"
CLEAN_STYLE_ID = 1
API = f"{PRICING}/settlement-pricing"


def js(x) -> str:
    """A number as JavaScript's String(x) writes it; None as '' (the scanner's `?? ''`)."""
    if x is None:
        return ""
    if isinstance(x, bool):
        return "true" if x else "false"
    if isinstance(x, (int, float)):
        f = float(x)
        return str(int(f)) if f.is_integer() else repr(f)
    return str(x)


def iso(t: datetime) -> str:
    """new Date().toISOString()"""
    t = t.astimezone(timezone.utc)
    return f"{t:%Y-%m-%dT%H:%M:%S}.{t.microsecond // 1000:03d}Z"


def title(s) -> str:
    """(s || '').toLowerCase().replace(/\\b\\w/g, c => c.toUpperCase())"""
    out, prev = [], False
    for ch in (s or "").lower():
        word = ch.isalnum() or ch == "_"
        out.append(ch.upper() if word and not prev else ch)
        prev = word
    return "".join(out)


def _post(pricing: Pricing, url: str, body: dict) -> dict:
    """The scanner's post(): the answer's result (or the answer itself); refused when it has neither."""
    got = pricing.ask("POST", url, json=body)
    if not isinstance(got, dict) or (not got.get("result") and not got.get("data")):
        raise Refused(f"no data ({str(got)[:120]})")
    return got.get("result") or got


def _breakdown(res: dict) -> dict:
    fb = res.get("fulfillmentBreakdowns") or {}
    got = fb.get(FULFILMENT) or next(iter(fb.values()), None)
    if not got:
        raise ConnectionError(f"no {FULFILMENT} breakdown")
    return got


# ---------------------------------------------------------------- 1. incentive anchors + TP events

def anchor_of(x: dict):
    """The incentive anchor settlement the portal applies to the style's listing, None when it has none."""
    return (x.get("currentListingPriceBreakdown") or {}).get("anchorSettlement")


def anchors_text(pricing: Pricing, recs: list[dict], seller: str, now: datetime) -> str:
    # The anchor the portal applies is the listing's own anchorSettlement; recommendedSettlementAmount is only the
    # price Myntra suggests (8 Dec 2026, checked on every account: a style whose listing has no anchorSettlement gets
    # the incentive rates at every price, e.g. all of EXIM's bag recommendations).
    anchors: dict = {}
    for x in recs:
        if x.get("sourceType") != "INCENTIVE" or anchor_of(x) is None:
            continue
        old = anchors.get(x.get("styleId"))
        if old and str(old.get("updatedOn")) > str(x.get("updatedOn")):
            continue
        anchors[x.get("styleId")] = x
    tp_recs = [x for x in recs if x.get("sourceType") == "TP" and x.get("recommendedSettlementAmount") is not None
               and x.get("rateCardValidityStart")]
    tp_rate = {"commission": 0, "fixedFee": 3, "probed": "default"}

    def parse(t):
        return datetime.fromisoformat(str(t).replace("Z", "+00:00"))
    live = next((x for x in tp_recs if parse(x["rateCardValidityStart"]) <= now <= parse(x["rateCardValidityEnd"])), None)
    if live:
        try:
            v = _post(pricing, f"{API}/view", {"styleId": live["styleId"]})
            res = _post(pricing, f"{API}/calculate/CALCULATE_SELLING_PRICE", {
                "styleId": live["styleId"], "brand": v.get("brand"), "article": v.get("article"),
                "articleTypeName": v.get("articleTypeName"), "gender": v.get("gender"),
                "masterCategory": v.get("masterCategory"), "articleLevel": v.get("articleLevel"),
                "mrp": (v.get("mrpBreakdown") or {}).get("sellingPrice"), "settlementAmount": 100,
                "startTime": iso(now), "endTime": iso(now + timedelta(days=180))})
            p = next(iter((res.get("fulfillmentBreakdowns") or {}).values()), None)
            if res.get("rateCardType") == "TP" and p:
                tp_rate = {"commission": round(p["commissionPercentage"] / 1.18, 4),
                           "fixedFee": round(p["fixedFee"] / 1.18, 2), "probed": str(live["styleId"])}
        except Exception as exc:  # noqa: BLE001 - the scanner goes on with the defaults
            log.warning("TP rate probe failed, using defaults: %s", exc)
    lines = [f"# seller={seller} fetched={iso(now)} source=fetchRecommendationsFilter records={len(recs)} "
             f"anchors={len(anchors)} tp_records={len(tp_recs)} tp_commission_pct={js(tp_rate['commission'])} "
             f"tp_fixed_fee={js(tp_rate['fixedFee'])} tp_probe_style={tp_rate['probed']}"]
    for x in sorted(anchors.values(), key=lambda x: x["styleId"]):
        tol = (x.get("currentListingPriceBreakdown") or {}).get("tolerance")
        lines.append("|".join(["type=incentive", f"style={js(x['styleId'])}",
                               f"brand={(x.get('styleMeta') or {}).get('brandName') or ''}",
                               f"settlement={js(anchor_of(x))}",
                               f"tolerance={js(0.5 if tol is None else tol)}", f"optin={1 if x.get('optInStatus') else 0}",
                               f"updated={x.get('updatedOn') or ''}"]))
    for x in sorted(tp_recs, key=lambda x: x["styleId"]):
        split = x.get("recommendedPriceBreakdownByType") or {}
        b = split.get(FULFILMENT) or next(iter(split.values()), None) or {}
        lines.append("|".join(["type=tp", f"style={js(x['styleId'])}",
                               f"brand={(x.get('styleMeta') or {}).get('brandName') or ''}",
                               f"settlement={js(x['recommendedSettlementAmount'])}", f"from={x['rateCardValidityStart']}",
                               f"to={x.get('rateCardValidityEnd')}", f"cohort={x.get('tpTypeLabel') or x.get('tpType') or ''}",
                               f"optin={1 if x.get('optInStatus') else 0}", f"commission={js(b.get('commissionPercentage'))}",
                               f"fixedfee={js(b.get('fixedFee'))}"]))
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------- charges per style (eDots, 22 Dec 2026)
# Myntra's settlement = Sell Price - commission - fixed fee - whatever else it charges that style. The first such charge
# was the collection cost; any later one is found the same way and gets its own column by itself (owner, 22 Dec 2026).

CHARGE_SP = (700, 1500, 2900)       # the first finds a charge, the three together its share and its fixed rupees
SAME = 0.03                         # the portal rounds every part to paise
OTHER = "Other Charge"
# parts of the answer that are not a charge off the settlement, or that the calculator has already
NOT_CHARGES = {"sellingPrice", "sellingPriceExcludeGtaFees", "settlementAmount", "gtaFee", "commissionAmount",
               "commissionPercentage", "fixedFee", "incentiveAmount", "incentiveCommissionPercentage", "incentiveFixedCost",
               "logisticsGstRate", "anchorSettlement", "anchorPrice", "tolerance", "calculatedTcsAmount", "calculatedTdsAmount"}


def charge_name(field: str) -> str:
    """collectionCostAmount -> Collection Cost."""
    words = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", " ", re.sub(r"Amount$", "", field))
    return re.sub(r"[^A-Za-z0-9 ]", " ", words).strip().title() or OTHER


def extra_charges(split: dict) -> dict[str, float]:
    """{name: Rs} of what the settlement lost beyond commission and fixed fee, in one answer. Fields that add up to it give
    the names; a rest no field explains is OTHER, so the price is right whatever Myntra calls it."""
    gap = (float(split["sellingPriceExcludeGtaFees"]) - float(split["settlementAmount"])
           - float(split["commissionAmount"] or 0) - float(split["fixedFee"] or 0))
    if abs(gap) <= SAME:
        return {}
    parts = {k: float(v) for k, v in split.items() if isinstance(v, (int, float)) and not isinstance(v, bool) and v
             and k not in NOT_CHARGES and not k.startswith("max") and "percent" not in k.lower()}
    for n in range(len(parts), 0, -1):
        for some in combinations(sorted(parts), n):
            if abs(sum(parts[k] for k in some) - gap) <= SAME:
                return {charge_name(k): parts[k] for k in some}
    return {OTHER: gap}


def fit(points: list[tuple[float, float]]) -> tuple[float, float] | None:
    """(share of the Sell Price, fixed Rs) of a charge read at three Sell Prices; None when it is not such a charge."""
    (x1, y1), (x2, y2), (x3, y3) = points
    share = round((y3 - y1) / (x3 - x1), 5)
    fixed = round(y3 - share * x3, 2)
    if abs(fixed) <= 0.05:                              # a plain share: the highest price has the least rounding
        share, fixed = round(y3 / x3, 5), 0.0
    return (share, fixed) if abs(y1 - share * x1 - fixed) <= 0.06 and abs(y2 - share * x2 - fixed) <= 0.06 else None


NO_LIMIT = 9999


def incentive_prices(slabs: dict | None) -> list[int]:
    """The List Prices at which a Brand x Category's rate card has an incentive (2 rupees off every slab edge)."""
    if not slabs or not slabs.get("G"):
        return []
    step = {k: [(float(x), float(v or 0)) for x, v in (p.split(":") for p in (slabs.get(k) or "0:0").split(","))] for k in "GIJ"}

    def at(k: str, x: float) -> float:
        return next((v for a, v in reversed(step[k]) if x >= a), step[k][0][1])
    edges = {a for k in "IJ" for a, _ in step[k]}
    out = []
    for lp in range(MIN_SP, MAX_SP + 1):
        sell = lp - at("G", lp)
        if (at("I", sell) or at("J", sell)) and all(abs(sell - e) > 2 for e in edges) and at("G", lp - 2) == at("G", lp + 2):
            out.append(lp)
    return out


def tp_events(path: Path) -> list[dict]:
    """The TP lines of a portal_anchors file."""
    return [{"style": int(dict(p.split("=", 1) for p in ln.split("|"))["style"])}
            for ln in path.read_text(encoding="utf-8").splitlines() if ln.startswith("type=tp|")]


def has_incentive(split: dict) -> bool:
    return bool(split.get("incentiveFixedCost") or split.get("incentiveCommissionPercentage"))


def incentive_limit(first: dict, prices: list[int], quote) -> float | None:
    """Up to which List Price the style keeps the incentive, measured on the portal: Myntra drops it above a style's own
    price, which the recommendation gives only roughly and not for every style (22 Dec 2026). `first` is the answer at the
    highest of `prices`; NO_LIMIT when the style still has it there, None when the rate card has no incentive."""
    if not prices:
        return None
    if has_incentive(first):
        return NO_LIMIT
    lo, hi = -1, len(prices) - 1
    while hi - lo > 1:
        mid = (lo + hi) // 2
        if has_incentive(quote(prices[mid])):
            lo = mid
        else:
            hi = mid
    return prices[lo] + 0.99 if lo >= 0 else 1      # the portal prices whole rupees: 930.99 is asked as 930


def charges(pricing: Pricing, rows: list[tuple[int, str, str]], views: dict, seller: str, folder: Path,
            now: datetime | None = None, slabs: dict | None = None, skip_limit: frozenset | set = frozenset()) -> dict:
    """Read every style's own charges from the portal's settlement calculator into portal_charges_<seller>_<date>.txt
    ("style" or "style|name|share|fixed Rs" lines). The clean style id 1 never shows them, so it is asked per style.
    The same answers give each style's incentive limit (portal_limits_<seller>_<date>.txt, "style|List Price"), but not for
    `skip_limit`: a TP event replaces the rate card.
    Returns {found: {name: styles}, unread: [styles]}; an unread style is left out (the calculator says NOT READ), never 0."""
    now = now or datetime.now(timezone.utc)
    styles = {sid: (brand, category) for sid, brand, category in rows}
    prices = {key: incentive_prices((slabs or {}).get(key)) for key in set(styles.values())}
    limits: dict[int, float] = {}

    def one(sid: int):
        try:
            view = views.get(styles[sid]) or pricing.style(sid)
            if not view:
                return sid, None
            on = [] if sid in skip_limit else prices[styles[sid]]
            probe = on[-1] if on else CHARGE_SP[0]
            first = pricing.settlement_at(view, probe, sid)
            if (limit := incentive_limit(first, on, lambda sp: pricing.settlement_at(view, sp, sid))) is not None:
                limits[sid] = limit
            if not extra_charges(first):
                return sid, {}
            others = sorted(CHARGE_SP, key=lambda sp: -abs(sp - probe))[:2]
            quotes = [q for _, q in sorted([(probe, first)] + [(sp, pricing.settlement_at(view, sp, sid)) for sp in others],
                                           key=lambda x: x[0])]
            sells, got = [float(q["sellingPriceExcludeGtaFees"]) for q in quotes], [extra_charges(q) for q in quotes]
            out = {name: fit([(x, g.get(name, 0.0)) for x, g in zip(sells, got)]) for name in sorted({n for g in got for n in g})}
            if None in out.values():
                log.warning("style %s: a charge that is no share and no fixed amount: %s", sid, got)
                return sid, None
            return sid, out
        except (Refused, ConnectionError, KeyError, TypeError, ZeroDivisionError) as exc:
            log.warning("charges of style %s not read: %s", sid, exc)
            return sid, None
    with ThreadPoolExecutor(CHARGE_THREADS) as pool:
        got = dict(pool.map(one, styles))
    lines = [f"# seller={seller} fetched={iso(now)} styles={len(got)}"]
    for sid, parts in sorted(got.items()):
        if parts is not None:
            lines += [f"{sid}|{name}|{js(share)}|{js(fixed)}" for name, (share, fixed) in parts.items()] or [str(sid)]
    (folder / f"portal_charges_{seller}_{now.astimezone(timezone.utc):%Y-%m-%d}.txt").write_text(
        "\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    (folder / f"portal_limits_{seller}_{now.astimezone(timezone.utc):%Y-%m-%d}.txt").write_text(
        "\n".join([lines[0], *(f"{sid}|{js(x)}" for sid, x in sorted(limits.items()) if got[sid] is not None)]) + "\n",
        encoding="utf-8", newline="\n")
    log.info("Incentive limits: %d styles read, %d with a limit", len(limits), sum(x < NO_LIMIT for x in limits.values()))
    found = Counter(name for parts in got.values() if parts for name in parts)
    unread = [sid for sid, parts in got.items() if parts is None]
    log.info("Charges per style: %d styles, %s, %d not read", len(got), dict(found) or "none", len(unread))
    return {"found": dict(found), "unread": unread}


# ---------------------------------------------------------------- 2-4. style details + scan

class Scan:
    def __init__(self, pricing: Pricing, now: datetime):
        self.pricing, self.now = pricing, now
        self.errors: list[str] = []

    def calc(self, kind: str, body: dict) -> dict:
        """One calculator answer: {split: the PPMP breakdown, card: rateCardType}. An answer now and then comes without
        its breakdown (MAIN, 8 Dec 2026); asked again it comes."""
        for n in range(4):
            res = _post(self.pricing, f"{API}/calculate/{kind}", body)
            try:
                return {"split": _breakdown(res), "card": res.get("rateCardType") or ""}
            except ConnectionError:
                if n == 3:
                    raise
        raise AssertionError("unreachable")

    def scan(self, r: dict) -> dict:
        v = r["view"]
        base = {"brand": v.get("brand"), "article": v.get("article"), "articleTypeName": v.get("articleTypeName"),
                "gender": v.get("gender"), "masterCategory": v.get("masterCategory"), "articleLevel": v.get("articleLevel"),
                "mrp": max((v.get("mrpBreakdown") or {}).get("sellingPrice") or 0, MAX_SP + 1),
                "startTime": iso(self.now), "endTime": iso(self.now + timedelta(days=180))}
        sid = CLEAN_STYLE_ID
        try:
            self.calc("CALCULATE_SETTLEMENT_AMOUNT", {**base, "styleId": sid, "sellingPrice": MIN_SP})
        except Exception:  # noqa: BLE001 - as the scanner: the real style then
            sid = r.get("scanId") or r["styleId"]
            log.info("%s | %s: clean style id refused, using %s", r["brand"], r["category"], sid)
        cache: dict[int, dict] = {}

        def at(sp: int) -> dict:
            if sp not in cache:
                p = self.calc("CALCULATE_SETTLEMENT_AMOUNT", {**base, "styleId": sid, "sellingPrice": sp})["split"]
                cache[sp] = {"sp": sp, "gt": p.get("gtaFee"), "ex": p.get("sellingPriceExcludeGtaFees"),
                             "c": p.get("commissionPercentage"), "f": p.get("fixedFee"),
                             "i": p.get("incentiveFixedCost") or 0, "j": p.get("incentiveCommissionPercentage") or 0}
            return cache[sp]

        def key(o):
            return (o["c"], o["f"], o["gt"], o["i"], o["j"])
        pts = [at(sp) for sp in range(MIN_SP, MAX_SP + 1, STEP)]

        def refine(lo, hi):
            a, b = lo, hi
            ka = key(at(lo))
            while b - a > 1:
                m = (a + b) >> 1
                if key(at(m)) == ka:
                    a = m
                else:
                    b = m
            if key(at(b)) != key(at(hi)):
                refine(b, hi)
        for k in range(1, len(pts)):
            if key(pts[k - 1]) != key(pts[k]):
                refine(pts[k - 1]["sp"], pts[k]["sp"])

        all_ = sorted(cache.values(), key=lambda p: p["sp"])
        out = {k: segments(all_, lambda p, k=k: p[k]) for k in ("c", "f", "i", "j")}
        g, pg = [], object()
        for p in all_:
            if p["gt"] != pg:
                g.append(f"{js(p['sp']) if g else '0'}:{js(p['gt'])}")
                pg = p["gt"]
        return {"C": out["c"], "F": out["f"], "I": out["i"], "J": out["j"], "G": ",".join(g), "calls": len(cache),
                "check": self.check(r, base)}

    def check(self, r: dict, base: dict) -> list | None:
        if r["status"] != "OK":
            return None
        points, st = [], MIN_SP
        while st <= MAX_SP * 0.8:
            try:
                res = self.calc("CALCULATE_SELLING_PRICE", {**base, "styleId": r["styleId"], "settlementAmount": st})
                points.append([st, res["split"].get("sellingPrice"), res["card"]])
            except Exception:  # noqa: BLE001 - a settlement above what the style's MRP allows
                pass
            st += CHECK_STEP / 2
            st = int(st) if float(st).is_integer() else st
        return points


def segments(all_: list[dict], vf) -> str:
    """The scanner's fn(): the value as a step function of Sell Price excl GT, "x:value" at each change from 0 to
    MAX_SP; where two GT bands overlap, the higher List Price wins."""
    runs: list[dict] = []
    for p in all_:
        last = runs[-1] if runs else None
        if last and last["v"] == vf(p) and last["gt"] == p["gt"]:
            last["b"] = p["ex"]
        else:
            runs.append({"a": p["ex"], "b": p["ex"], "v": vf(p), "gt": p["gt"]})

    def val(x):
        v = None
        for q in runs:
            if q["a"] <= x <= q["b"]:
                v = q["v"]
        if v is not None:
            return v
        if x < runs[0]["a"]:
            return runs[0]["v"]
        best = runs[0]
        for q in runs:
            if q["b"] < x:
                best = q
        return best["v"]
    out, pv = [], object()
    for x in range(0, MAX_SP + 1):
        cur = val(x)
        if cur != pv:
            out.append(f"{x}:{js(cur)}")
            pv = cur
    return ",".join(out)


def line(r: dict, d: dict | None, status: str | None = None) -> str:
    v = r.get("view") or {}
    lvl = v.get("articleLevel")
    return "|".join([f"brand={r['brand']}", f"category={r['category']}", f"gender={title(v.get('gender'))}",
                     f"style={r['styleId']}", f"level={'' if lvl is None else js(lvl)}", f"status={status or r['status']}",
                     f"C={(d or {}).get('C') or ''}", f"F={(d or {}).get('F') or ''}", f"I={(d or {}).get('I') or ''}",
                     f"J={(d or {}).get('J') or ''}", f"G={(d or {}).get('G') or ''}"])


def portal_data(pricing: Pricing, seller: str, rows: list[dict], recs: list[dict], folder: Path,
                now: datetime | None = None, others: dict | None = None) -> dict:
    """Scan `rows` ({brand, category, styleId}, one per Brand x Category) and write the three files into `folder`.
    A Brand x Category without an answer is asked again at the end with `others` ({(brand, category): [style ids]}).
    Returns {views: {(brand, category): style view}, slabs: {(brand, category): {C, F, I, J, G}}, errors: [...]}."""
    now = now or datetime.now(timezone.utc)
    stamp = f"{now.astimezone(timezone.utc):%Y-%m-%d}"
    folder.mkdir(parents=True, exist_ok=True)
    (folder / f"portal_anchors_{seller}_{stamp}.txt").write_text(anchors_text(pricing, recs, seller, now), encoding="utf-8",
                                                                  newline="\n")
    s = Scan(pricing, now)
    look_up(pricing, rows, s.errors)

    lines, checks, slabs, failed, lock, todo = [], {}, {}, [], threading.Lock(), list(rows)

    def done(r, d):
        lines.append(line(r, d))
        slabs[(r["brand"], r["category"])] = d
        if d["check"] is not None:
            checks[f"{r['brand']}|{r['category']}"] = {"style": r["styleId"], "points": d["check"]}

    def worker():
        while True:
            with lock:
                if not todo:
                    return
                r = todo.pop(0)
            if r["status"] == "ERROR":
                with lock:
                    lines.append(line(r, None))
                continue
            try:
                try:
                    d = s.scan(r)
                except Exception as exc:  # noqa: BLE001 - a passing refusal (EXIM 8 Dec 2026: Chemistry Dresses left
                    log.warning("%s | %s: %s, asked again", r["brand"], r["category"], exc)    # with no GT): once more
                    d = s.scan(r)
                with lock:
                    done(r, d)
                log.info("%s | %s (%s) - %d calls", r["brand"], r["category"], r["status"], d["calls"])
            except Exception as exc:  # noqa: BLE001 - asked again below
                with lock:
                    failed.append(r)
                log.warning("%s | %s: %s", r["brand"], r["category"], exc)
    threads = [threading.Thread(target=worker) for _ in range(CONCURRENCY)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()
    for r in failed:        # 22 Dec 2026: DressBerry Shirts had no answer twice and was priced with GT 0
        why = None
        for sid in [r["styleId"], *(x for x in (others or {}).get((r["brand"], r["category"]), []) if x != r["styleId"])][:RETRY_STYLES]:
            time.sleep(RETRY_WAIT)
            try:
                again = {**r, "styleId": sid, "view": _post(pricing, f"{API}/view", {"styleId": sid})}
                done(again, s.scan(again))
                r["view"] = again["view"]
                log.info("%s | %s: read with style %s", r["brand"], r["category"], sid)
                break
            except Exception as exc:  # noqa: BLE001 - the next style
                why = exc
        else:                       # the scanner's ERROR line
            s.errors.append(f"{r['brand']} | {r['category']} | {r['styleId']}: {why}")
            lines.append(line(r, None, "ERROR"))

    head = (f"# seller={seller} fetched={iso(datetime.now(timezone.utc))} fulfilment={FULFILMENT} min_sp={MIN_SP} "
            f"max_sp={MAX_SP} step={STEP} clean_style={CLEAN_STYLE_ID}")
    text = "\n".join([head, *(f"# ERROR {e}" for e in s.errors), *sorted(lines)]) + "\n"
    (folder / f"portal_slabs_{seller}_{stamp}.txt").write_text(text, encoding="utf-8", newline="\n")
    (folder / f"portal_check_{seller}_{stamp}.json").write_text(json.dumps(
        {"seller": str(seller), "fetched": iso(datetime.now(timezone.utc)), "mode": "by_settlement", "styles": checks},
        separators=(",", ":")), encoding="utf-8", newline="\n")
    return {"views": {(r["brand"], r["category"]): r["view"] for r in rows if r.get("view")},
            "slabs": slabs, "errors": s.errors}


# ---------------------------------------------------------------- the rate card export (Rate Cards > Search)

COM_HEAD = ["Rate Date", "Brand Filter", "Fulfilment Mode", "Brand", "Master Category", "Article Type", "Gender",
            "Lower Limit", "Upper Limit", "Commission Percentage", "Commission Model", "Term Start", "Term End",
            "Minimum Commission", "Brand Code", "Article Type Code", "Term ID"]
FF_HEAD = ["Rate Date", "Brand Filter", "Fulfilment Mode", "Brand", "Master Category", "Article Type", "Gender",
           "Lower Limit", "Upper Limit", "Fixed Fee", "Incentive Value", "Commission Model", "Term Start", "Term End",
           "Brand Code", "Article Type Code", "Term ID"]
MKT_HEAD = ["Rate Date", "Brand Filter", "Fulfilment Mode", "Brand", "Master Category", "Article Type", "Gender",
            "Commission Model", "Term Start", "Term End", "brandType", "collectionFrequency", "contributionPercentage",
            "Contribution Basis", "Brand Code", "Article Type Code", "Term ID"]


def look_up(pricing: Pricing, rows: list[dict], errors: list[str]) -> dict:
    """Each row's style view (brand / article codes, gender); an invalid style takes a proxy of the same brand and
    category, else it is named in `errors`. Returns {(brand, category): view}."""
    for r in rows:
        try:
            r["view"] = _post(pricing, f"{API}/view", {"styleId": r["styleId"]})
            r["status"] = "OK"
        except Exception as exc:  # noqa: BLE001 - an invalid style: a proxy below
            r["status"], r["error"] = "INVALID", str(exc)
    for r in [x for x in rows if x["status"] == "INVALID"]:
        b = next((x for x in rows if x.get("view") and x["brand"] == r["brand"]), None)
        c = next((x for x in rows if x.get("view") and x["category"] == r["category"]), None)
        if b and c:
            r["view"] = {**c["view"], "brand": b["view"]["brand"], "brandName": r["brand"]}
            r["scanId"], r["status"] = b["styleId"], "PROXY"
            log.warning("PROXY %s | %s: style %s invalid (%s)", r["brand"], r["category"], r["styleId"], r["error"])
        else:
            r["status"] = "ERROR"
            errors.append(f"{r['brand']} | {r['category']} | {r['styleId']}: {r['error']}")
    return {(r["brand"], r["category"]): r["view"] for r in rows if r.get("view")}


def export(path: Path, pricing: Pricing, views: dict, day: date) -> int:
    """The Rate Card Search download of every scanned Brand x Category, valid on `day`. Returns the terms found."""
    from ..core.xlsx import write_sheets
    keys = [k for k, v in views.items() if v.get("brand") and v.get("article")]
    terms = pricing.rate_card([(views[k]["brand"], views[k]["article"], views[k]["gender"]) for k in keys], day)
    com, ff, mkt = [], [], []
    for (brand, category), t in zip(keys, terms):
        v = views[(brand, category)]
        head = [day.isoformat(), "Rate Card Search", "", brand, title(v.get("masterCategory")), category, title(v.get("gender"))]
        codes = [v.get("brand"), v.get("article")]
        if c := t.get("commission"):
            model = " ".join(w.capitalize() for w in str(c.get("model") or "").split("_")).replace(" And ", " and ")
            for s in sorted(c.get("commissionSlab") or [], key=lambda s: s["lowerLimit"]):
                com.append(head + [s["lowerLimit"], s["upperLimit"], s["commission"], model, c.get("startedOn"),
                                   c.get("endedOn"), c.get("minimumCommission"), *codes, c.get("id")])
        if f := t.get("fixedfee"):
            for s in sorted(f.get("fixedFee") or [], key=lambda s: s["start"]):
                ff.append(head + [s["start"], s["end"], s["value"], s.get("incentiveValue") or 0, "", f.get("startedOn"),
                                  f.get("endedOn"), *codes, f.get("id")])
        if m := t.get("sellermarketing"):
            mkt.append(head + ["", m.get("startedOn"), m.get("endedOn"), m.get("brandType"), m.get("collectionFrequency"),
                               m.get("contributionPercentage"), m.get("contributionBasis"), *codes, m.get("id")])
    write_sheets(path, [("Commission", COM_HEAD, com), ("Fixed Fee", FF_HEAD, ff), ("Seller Marketing", MKT_HEAD, mkt)])
    return sum(1 for t in terms for x in t.values() if x)
