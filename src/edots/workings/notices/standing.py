"""What the portals say and how they rate us: announcements, tier, breaches, style ratings."""
from __future__ import annotations

import html
import re
from datetime import date, datetime, timedelta, timezone

IST = timezone(timedelta(hours=5, minutes=30))
NOTICE_COLS = ["DATE", "PORTAL", "ACCOUNT", "ID", "TITLE", "TEXT", "PRIORITY", "EXPIRES", "FIRST SEEN"]
STANDING_COLS = ["DAY", "PORTAL", "ACCOUNT", "MEASURE", "VALUE", "BETTER"]
RATING_COLS = ["ACCOUNT", "STYLE ID", "RATING", "RATINGS", "DAY", "RATING BEFORE", "DAY BEFORE"]
REPORT_READY = re.compile(r"\bis generated\s*$", re.I)
TIERS = ["wood", "bronze", "silver", "gold", "diamond", "platinum"]      # Flipkart's, lowest first
DROP, FEW, BASE_DAYS = 0.2, 10, 30     # a style's rating fell: by this much, with this many ratings, against a month ago


def when(value) -> date | None:
    """Myntra writes a time as epoch milliseconds or as ISO text."""
    if value in (None, ""):
        return None
    if isinstance(value, (int, float)) or str(value).isdigit():
        return datetime.fromtimestamp(int(value) / 1000, IST).date()
    try:
        return date.fromisoformat(str(value)[:10])
    except ValueError:
        return None


def plain(text, most: int = 1500) -> str:
    text = re.sub(r"<(br|/p|/li|/div)[^>]*>", "\n", str(text or ""), flags=re.I)
    text = html.unescape(re.sub(r"<[^>]+>", " ", text))
    return re.sub(r"\s*\n\s*", "\n", re.sub(r"[ \t\xa0]+", " ", text)).strip()[:most]


def announcements(rows: list[dict], account: str, today: date) -> list[dict]:
    """Myntra's announcements to an account -> NOTICES rows (first seen today; `merge` keeps an older day)."""
    out = []
    for r in rows:
        misc = r.get("misc") or {}
        title, text = plain(misc.get("title"), 300), plain(misc.get("content"))
        out.append(dict(zip(NOTICE_COLS, (when(r.get("activationDate")) or when(r.get("createdOn")), "MYNTRA", account,
                                          str(r["id"]), title or text[:80] or "No title", text, str(r.get("priority") or ""),
                                          when(r.get("expiryDate")), today))))
    return out


def _notice(portal: str, no, day, title, text, priority, today: date) -> dict:
    if (on := when(day)) is None:
        raise ValueError(f"{portal} notice without a readable date ({str(day)[:30]})")
    title, text = plain(title, 300), plain(text)
    return dict(zip(NOTICE_COLS, (on, portal, "", str(no), title or text[:80] or "No title", text, str(priority), None, today)))


def ajio_announcements(rows: list[dict], today: date) -> list[dict]:
    """AJIO's announcements (portals/ajio.py) -> NOTICES rows."""
    return [_notice("AJIO", r["id"], r["fromDate"], r["subject"], r.get("shortDesc"), "", today) for r in rows]


def flipkart_notifications(rows: list[dict], today: date) -> list[dict]:
    """Flipkart's notifications (portals/flipkart.py) -> NOTICES rows; it calls its urgent ones priority 0. "Orders is
    generated" only says that a report we asked for is ready: left out."""
    rows = [r for r in rows if not REPORT_READY.search(r["requestJson"].get("title") or "")]
    return [_notice("FLIPKART", r["notificationDetailId"], r["startDate"], r["requestJson"].get("title"),
                    r["requestJson"].get("notificationFragment"), "HIGH" if str(r.get("priority")) == "0" else "", today) for r in rows]


def ajio_measures(score: dict) -> list[tuple[str, object, str]]:
    """My Score of a store -> measures; a store without orders in the cycle has none."""
    if not score.get("totalSellerOrders"):
        return []
    out = [(name, score.get(key), better) for name, key, better in
           (("Score", "totalScore", "high"), ("Not ready to ship in time %", "rtsBreachPercent", "low"), ("Not picked up in time %", "pickUpBreachPercent", "low"),
            ("Cancelled quantity %", "cancelPercent", "low"), ("Customer returns %", "returnPercent", "low"))]
    out = [x for x in out if x[1] not in (None, "")]
    if not out:
        raise ValueError("AJIO's seller score came in another shape")
    return out


def merge(old: list[dict], new: list[dict]) -> tuple[list[dict], list[dict]]:
    """(every notice, the ones never seen before)."""
    key = lambda r: (r["PORTAL"], r["ACCOUNT"], r["ID"])  # noqa: E731
    have = {key(r): r for r in old}
    fresh = [r for r in new if key(r) not in have]
    for r in new:
        have[key(r)] = {**r, "FIRST SEEN": have.get(key(r), r)["FIRST SEEN"]}
    return list(have.values()), fresh


def flipkart_measures(tier: dict, metrics: dict) -> list[tuple[str, object, str]]:
    """(measure, value, which way is better) of darwin/finalTier and tiering-metrics; a missing value is left out."""
    if not tier.get("tier"):
        raise ValueError("Flipkart's tier answer has no tier")
    out: list[tuple[str, object, str]] = [("Seller tier", str(tier["tier"]).lower(), "tier")]
    for key, name, better in (("breaches", "Breaches", "low"), ("cancellation", "Cancellations", "low"),
                              ("returns", "Returns", "low"), ("productRatings", "Product ratings", "high")):
        part = tier.get(key) or {}
        out += [(name, part.get("value"), better), (f"{name}: tier", str(part.get("tier") or "").lower() or None, "tier")]
    data = metrics.get("metrics_data") or {}
    out += [("Orders cancelled by us", data.get("seller_cancellation_units"), "low"),
            ("Orders dispatched late", data.get("dbd_breach_units"), "low")]
    return [x for x in out if x[1] not in (None, "")]


def myntra_measures(overview: dict) -> list[tuple[str, object, str]]:
    """seller-tier/overview -> measures."""
    data = overview.get("data") or {}
    orders = data.get("order_performance") or {}
    out = [(name, (orders.get(key) or {}).get("pct"), better) for key, name, better in
           (("fulfillment", "Orders fulfilled %", "high"), ("returns", "Returns %", "low"), ("cancellations", "Cancellations %", "low"))]
    speed = (data.get("fulfillment_speed") or {}).get("regional_utilisation") or {}
    out.append(("Regional utilisation %", speed.get("pct"), "high"))
    out = [x for x in out if x[1] not in (None, "")]
    if not out:
        raise ValueError("Myntra's seller tier overview came in another shape")
    return out


def quarter_name(text: str) -> str:
    """Myntra names a quarter by the time stamp of its first day: 2026-10-01T00:00+05:30[Asia/Kolkata] = quarter from Oct 2026."""
    return re.sub(r"(\d{4}-\d{2}-\d{2})T[\d:.+]+Z?(?:\[[^\]]*\])?", lambda m: f"quarter from {date.fromisoformat(m[1]):%b %Y}", text)


def scorecard(answer: dict) -> list[tuple[str, object, str]]:
    """seller-performance/dashboard: the newest quarter's stars and tier."""
    quarters = [q for q in answer.get("data") or [] if q.get("evalQuarter")]
    if not quarters:
        raise ValueError("no quarter in the answer")
    q = max(quarters, key=lambda x: str(x.get("dataInsertTime") or ""))
    quarter = quarter_name(str(q["evalQuarter"]))
    return [x for x in ((f"Stars, {quarter}", q.get("totalStars"), "high"),
                        (f"Seller tier, {quarter}", q.get("finalSellerTier"), "")) if x[1] not in (None, "")]


def number(value) -> float | None:
    try:
        return float(str(value).replace("%", "").replace(",", ""))
    except ValueError:
        return None


def worse(before, now, better: str) -> bool:
    """Whether `now` is worse than `before`; False when it cannot be told."""
    if better == "tier":
        a, b = str(before).lower(), str(now).lower()
        return a in TIERS and b in TIERS and TIERS.index(b) < TIERS.index(a)
    a, b = number(before), number(now)
    return a is not None and b is not None and better in ("low", "high") and (b > a if better == "low" else b < a)


def compare(history: list[dict], today: date) -> list[dict]:
    """Each measure's newest value beside its value a week before that (else the oldest there is)."""
    by: dict[tuple, list[dict]] = {}
    for r in history:
        by.setdefault((r["PORTAL"], r["ACCOUNT"], r["MEASURE"]), []).append(r)
    out = []
    for (portal, account, measure), rows in by.items():
        rows.sort(key=lambda r: r["DAY"])
        now = rows[-1]
        if (today - now["DAY"]).days > 14:       # a quarter that is over, a measure the portal dropped
            continue
        earlier = [r for r in rows[:-1] if r["DAY"] <= now["DAY"] - timedelta(days=7)]
        before = earlier[-1] if earlier else rows[0] if len(rows) > 1 else None
        out.append({"portal": portal, "account": account, "measure": measure, "value": now["VALUE"], "day": now["DAY"],
                    "before": before and before["VALUE"], "before_day": before and before["DAY"],
                    "worse": bool(before) and worse(before["VALUE"], now["VALUE"], now["BETTER"]), "tier": now["BETTER"] == "tier"})
    return out


def ratings(old: list[dict], account: str, read: dict[str, dict], today: date) -> list[dict]:
    """The account's STYLE RATINGS rows after today's reading. The rating to compare with moves on once a month; a style
    not in the reading keeps its row (Myntra's list now and then leaves styles out)."""
    have = {r["STYLE ID"]: r for r in old if r["ACCOUNT"] == account}
    for style, x in read.items():
        if x.get("average") in (None, "") or not x.get("ratings"):
            continue
        now, row = round(float(x["average"]), 2), have.get(style)
        base = (now, today) if row is None else (row["RATING BEFORE"], row["DAY BEFORE"])
        if row and (today - row["DAY BEFORE"]).days > BASE_DAYS:
            base = (row["RATING"], row["DAY"])
        have[style] = dict(zip(RATING_COLS, (account, style, now, int(x["ratings"]), today, *base)))
    return list(have.values())


def falls(rows: list[dict]) -> list[dict]:
    return [r for r in rows if r["RATINGS"] >= FEW and round(r["RATING BEFORE"] - r["RATING"], 2) >= DROP]


def drops(rows: list[dict], today: date) -> list[dict]:
    """Styles read within the last week whose rating fell, the biggest fall first."""
    got = [r for r in falls(rows) if (today - r["DAY"]).days <= 7]
    return sorted(got, key=lambda r: (r["RATING"] - r["RATING BEFORE"], r["STYLE ID"]))
