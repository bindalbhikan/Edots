"""Myntra Ads report, daily at 11 AM: PLA spend, ad revenue and ROI per ad account, campaign, placement and style.

Read only, from the Myntra Ads API (portals/myntra_ads.py) on the owner's saved login. For every ad account the login
opens that spent in the last 30 days:
  * yesterday, the last 7 days (per day) and the month to date (account summary, per day);
  * campaigns and placements over the last 30 days;
  * styles over the last 30 days (campaign -> ad group -> style views, paged), with BRAND / MASTER STYLE CODE from the
    one SKU master by MYNTRA STYLE ID, and an ACTION: PAUSE (spend with no sale), CHECK (ROI under
    MYNTRA_ADS_MIN_ROI), BOOST (ROI from MYNTRA_ADS_GOOD_ROI with 2+ units);
  * wallet (paid release orders, free PLA credit) and Myntra's suggestion cards;
  * (owner, 11 Dec 2026) an ACTION sheet first (only the styles to act on, money at stake first), stock per style from
    today's Seller_Inventory_Report of every Myntra account (made by the 9 AM reports batch, never asked for
    here) with "PAUSE: no stock" for a live style with none, yesterday's ROI against the 7 days, wallet days left,
    a 7-day ROI per day, expired campaigns last, and the best / worst placement.
Checks before anything is sent (data is never wrong): a campaign whose styles do not add up to its spend is left out of
STYLES and named; when the campaigns do not add up to the account's spend the CAMPAIGNS sheet is named; yesterday's
revenue / ROI are shown only when Myntra's revenue data is updated past the end of yesterday.
Ad revenue is Myntra's attributed revenue (direct + indirect, by order date), not the net sale.

Output: Drive AGENT WORK/MYNTRA/MYNTRA ADS/MYNTRA ADS REPORT.xlsx (replaced each run), a Telegram summary and the dashboard.
"""
from __future__ import annotations

import argparse
import logging
import tempfile
from collections import defaultdict
from datetime import date, datetime, timedelta
from pathlib import Path

from ..core import dashboard, myntra_shadow, telegram
from ..core.app import run_bot
from ..core.config import env, output_dir
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from ..portals import myntra_ads as ma

log = logging.getLogger("bindal.myntra_ads")
BOT = "myntra-ads"

FOLDER = ("MYNTRA", "MYNTRA ADS")   # AGENT WORK/MYNTRA/MYNTRA ADS: a portal's working in its folder (owner, 11 Dec 2026)
REPORT_NAME = "MYNTRA ADS REPORT.xlsx"
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
DAYS = 30                 # campaigns, placements and styles over the last 30 days
TOLERANCE = 1.0           # rupees: rounding between the API's levels

METRICS = ["SPEND", "REVENUE", "ROI", "UNITS", "IMPRESSIONS", "CLICKS", "CTR %", "CPC", "CVR %"]
STYLE_HEAD = ["ACCOUNT", "STYLE ID", "BRAND", "MASTER STYLE CODE", "PRODUCT", "LIVE IN", "LAST SPEND DATE",
              "SPEND TODAY", "STOCK", "CAMPAIGNS", *METRICS, "ACTION"]
COL = {h: i for i, h in enumerate(STYLE_HEAD)}
LIVE_CAMPAIGN = {"LIVE", "DAILY_BUDGET_MET"}
LIVE_AD_GROUP = "ADGROUP_STATUS_LIVE"
LOOKBACK = 8              # the last spend date: today and the 7 days before (live ad groups only)
INVENTORY_REPORT_ID = 16  # Seller_Inventory_Report: a snapshot made daily by the 9 AM reports batch
ACTION_ORDER = ("PAUSE: no stock", "PAUSE: no sale", "CHECK: low ROI", "BOOST: high ROI")


def _totals(spend, revenue, units, impressions, clicks) -> list:
    """SPEND .. CVR % from the sums (ratios worked out again, never averaged)."""
    return [round(spend, 2), round(revenue, 2), round(revenue / spend, 2) if spend else None, int(units),
            int(impressions), int(clicks), round(clicks * 100 / impressions, 2) if impressions else None,
            round(spend / clicks, 2) if clicks else None, round(units * 100 / clicks, 2) if clicks else None]


def flat(m: dict) -> dict:
    """A row's campaign_metrics -> plain sums."""
    b, p, r = m.get("budget_metrics") or {}, m.get("performance_metrics") or {}, m.get("revenue_metrics") or {}
    return {"spend": ma.num(b.get("budget_spend")), "revenue": ma.num(r.get("revenue")),
            "units": ma.num(r.get("units_sold")), "impressions": ma.num(p.get("impressions")),
            "clicks": ma.num(p.get("clicks"))}


def day_metrics(d: dict) -> dict:
    """A getSummary detailed_summary line -> plain sums."""
    m = d.get("reporting_metrics") or {}
    return {"spend": ma.num(m.get("total_budget_spend")), "revenue": ma.num(m.get("total_revenue")),
            "units": ma.num(m.get("units_sold")), "impressions": ma.num(m.get("impressions")),
            "clicks": ma.num(m.get("clicks"))}


def add(rows) -> dict:
    out = defaultdict(float)
    for r in rows:
        for k, v in r.items():
            out[k] += v
    return {k: out[k] for k in ("spend", "revenue", "units", "impressions", "clicks")}


def action(spend: float, revenue: float, units: float, min_roi: float, good_roi: float, no_sale: float,
           live: bool = False, stock: int | None = None) -> str:
    if live and stock == 0:          # an ad that runs on a style with no stock: every rupee is lost
        return "PAUSE: no stock"
    if spend >= no_sale and units == 0:
        return "PAUSE: no sale"
    roi = revenue / spend if spend else 0
    if spend >= no_sale and roi < min_roi:
        return "CHECK: low ROI"
    if roi >= good_roi and units >= 2:
        return "BOOST: high ROI"
    return ""


def last_spend(ads: ma.MyntraAds, acc: ma.AdAccount, campaign_id: str, ad_group_id: str, ids: set[str],
               today: date) -> tuple[dict[str, date], dict[str, float]]:
    """A live ad group's styles: {style id: last day with spend} over today and the LOOKBACK - 1 days before, and
    {style id: spend today} (today so far)."""
    last: dict[str, date] = {}
    now: dict[str, float] = {}
    for back in range(LOOKBACK):
        day = today - timedelta(days=back)
        for s in ads.report(acc, ma.VIEW_STYLE, day, day, campaign_id=campaign_id, ad_group_id=ad_group_id):
            sid, spend = str(s.get("product_id") or "").strip(), flat(s["campaign_metrics"])["spend"]
            if spend > 0:
                last.setdefault(sid, day)
                if back == 0:
                    now[sid] = spend
        if ids <= last.keys():
            break
    return last, now


def master_styles() -> dict[str, dict]:
    """MYNTRA STYLE ID -> {BRAND, MASTER STYLE CODE} from the one SKU master; {} when it cannot be read (named)."""
    from ..core import master_sheet as ms
    import polars as pl
    df = ms.load(Path(tempfile.mkdtemp(prefix="ads_master_")) / ms.FILE, removed=False)
    if "MYNTRA STYLE ID" not in df.columns:
        raise RuntimeError(f"{ms.FILE} has no MYNTRA STYLE ID column")
    cols = [c for c in ("Brand", "MASTER STYLE CODE") if c in df.columns]
    df = (df.select(pl.col("MYNTRA STYLE ID").cast(pl.Utf8).str.strip_chars().str.replace(r"\.0$", "").alias("ID"),
                    *[pl.col(c).cast(pl.Utf8) for c in cols])
          .filter(pl.col("ID").is_not_null() & (pl.col("ID") != "")).unique("ID", keep="first"))
    return {r["ID"]: r for r in df.iter_rows(named=True)}


def stock_by_style(today: date, checks: list[str]) -> dict[str, int]:
    """Style id -> units in stock (inventory count per SKU, the highest a warehouse lists, summed over the sizes) from
    today's Seller_Inventory_Report of each Myntra account. Its "sellable inventory count" is not used: it shows 0
    for styles that are in stock on www.myntra.com (11 Dec 2026). An account without today's report is named and
    its styles have no stock figure (never taken as 0)."""
    import io

    import polars as pl

    from ..core import clients
    from ..portals import myntra as mp
    frames = []
    for account in mp.ACCOUNTS:
        try:
            portal = clients.myntra(account)
            jobs = [j for j in portal.jobs(100) if j.get("reportId") == INVENTORY_REPORT_ID
                    and str(j.get("status")).upper() == "COMPLETED" and j.get("successFile")
                    and mp._ts(j.get("createdOn")) == today]
            if not jobs:
                checks.append(f"Myntra {account}: no inventory report made today - its styles have no STOCK")
                continue
            _, data = portal.download(max(jobs, key=lambda j: j.get("createdOn") or 0))
            clients.myntra_done(portal, account)
            df = pl.read_csv(io.BytesIO(data), infer_schema_length=0)
            frames.append(df.select(pl.col("style id").str.strip_chars().alias("ID"), pl.col("sku id"),
                                    pl.col("inventory count").cast(pl.Int64, strict=False).fill_null(0).alias("Q")))
        except Exception as exc:  # noqa: BLE001 - stock is extra: named, the report goes on
            checks.append(f"Myntra {account}: inventory report not read ({str(exc)[:80]}) - its styles have no STOCK")
    if not frames:
        return {}
    sku = pl.concat(frames).group_by("ID", "sku id").agg(pl.col("Q").max())
    return dict(sku.group_by("ID").agg(pl.col("Q").sum()).iter_rows())


def collect(ads: ma.MyntraAds, acc: ma.AdAccount, yday: date, checks: list[str]) -> dict | None:
    """Everything for one ad account, or None when it spent nothing in the last 30 days."""
    start30, month = yday - timedelta(days=DAYS - 1), yday.replace(day=1)
    summ = ads.summary(acc, min(start30, month), yday)
    days = {ma.day_of(d["date"]): day_metrics(d) for d in summ.get("detailed_summary") or []}
    last30 = add(v for k, v in days.items() if k >= start30)
    if not last30["spend"]:
        return None
    rev_upd = int(summ.get("last_updated_revenue_metrics") or 0)
    fresh = bool(rev_upd) and rev_upd >= ma.ms(yday, end=True)
    name = acc.name or acc.ad_account
    if not fresh:
        checks.append(f"{name}: Myntra's ad revenue is updated only till "
                      f"{datetime.fromtimestamp(rev_upd / 1000, ma.IST):%d %b %H:%M} - yesterday's revenue / ROI left out"
                      if rev_upd else f"{name}: Myntra gave no revenue update time - yesterday's revenue / ROI left out")

    campaigns = ads.report(acc, ma.VIEW_CAMPAIGN, start30, yday)
    camp_total = sum(flat(c["campaign_metrics"])["spend"] for c in campaigns)
    camp_ok = abs(camp_total - last30["spend"]) <= TOLERANCE
    if not camp_ok:
        checks.append(f"{name}: campaigns add up to {camp_total:,.2f}, the account to {last30['spend']:,.2f} "
                      "(last 30 days) - CAMPAIGNS sheet not complete")

    styles: list[dict] = []
    for c in campaigns:
        cm = flat(c["campaign_metrics"])
        if not cm["spend"]:
            continue
        got: list[dict] = []
        for ag in ads.report(acc, ma.VIEW_ADGROUP, start30, yday, campaign_id=c["campaign_id"]):
            if not flat(ag["campaign_metrics"])["spend"]:
                continue
            live = c.get("campaign_status") in LIVE_CAMPAIGN and ag.get("ad_group_status") == LIVE_AD_GROUP
            rows = [{"id": str(s.get("product_id") or "").strip(), "name": s.get("product_name") or "",
                     "campaign": c.get("campaign_name") or "", "ad_group": ag.get("ad_group_name") or "",
                     "live": live, "last": None, "today": 0.0, **flat(s["campaign_metrics"])}
                    for s in ads.report(acc, ma.VIEW_STYLE, start30, yday, campaign_id=c["campaign_id"],
                                        ad_group_id=ag["ad_group_id"])]
            if live:
                last, now = last_spend(ads, acc, c["campaign_id"], ag["ad_group_id"], {r["id"] for r in rows},
                                       yday + timedelta(days=1))
                for r in rows:
                    r["last"], r["today"] = last.get(r["id"]), now.get(r["id"], 0.0)
            got += rows
        style_spend = sum(g["spend"] for g in got)
        if abs(style_spend - cm["spend"]) > TOLERANCE:
            checks.append(f"{name}: campaign {c.get('campaign_name')} styles add up to {style_spend:,.2f} of "
                          f"{cm['spend']:,.2f} - its styles left out")
            continue
        styles += got

    placements = ads.report(acc, ma.VIEW_PLACEMENT, start30, yday)
    try:
        wallet = ads.wallet(acc)
    except ma.SessionExpired:
        raise
    except Exception as exc:  # noqa: BLE001 - the wallet is extra: named, the report goes on
        wallet = {}
        checks.append(f"{name}: wallet not read ({str(exc)[:80]})")
    try:
        cards = [c.get("title") for c in ads.action_cards(acc) if c.get("title")]
    except ma.SessionExpired:
        raise
    except Exception:  # noqa: BLE001 - suggestions only
        cards = []
    return {"acc": acc, "name": name, "days": days, "fresh": fresh, "rev_upd": rev_upd, "campaigns": campaigns,
            "camp_ok": camp_ok, "styles": styles, "placements": placements, "wallet": wallet, "cards": cards,
            "month": add(v for k, v in days.items() if k >= month),
            "week": add(v for k, v in days.items() if k > yday - timedelta(days=7)),
            "yday": days.get(yday) or add([])}


def style_rows(data: list[dict], master: dict, thresholds: tuple[float, float, float],
               stock: dict[str, int] | None = None) -> list[list]:
    """One row per account + style (summed over its campaigns), most spend first."""
    by: dict[tuple, dict] = {}
    for d in data:
        for s in d["styles"]:
            key = (d["name"], s["id"])
            row = by.setdefault(key, {"name": s["name"], "campaigns": set(), "live": set(), "last": None, "today": 0.0,
                                      "spend": 0.0, "revenue": 0.0, "units": 0.0, "impressions": 0.0, "clicks": 0.0})
            row["campaigns"].add(s["campaign"])
            if s.get("live"):
                row["live"].add(f"{s['campaign']} / {s['ad_group']}")
                row["today"] += s.get("today") or 0.0
                if s.get("last") and (row["last"] is None or s["last"] > row["last"]):
                    row["last"] = s["last"]
            for k in ("spend", "revenue", "units", "impressions", "clicks"):
                row[k] += s[k]
    out = []
    for (account, sid), r in sorted(by.items(), key=lambda kv: -kv[1]["spend"]):
        m = master.get(sid) or {}
        units = (stock or {}).get(sid)
        out.append([account, int(sid) if sid.isdigit() else sid, m.get("Brand") or "", m.get("MASTER STYLE CODE") or "",
                    r["name"], "; ".join(sorted(r["live"])), r["last"], round(r["today"], 2) if r["live"] else None,
                    units, ", ".join(sorted(r["campaigns"])),
                    *_totals(r["spend"], r["revenue"], r["units"], r["impressions"], r["clicks"]),
                    action(r["spend"], r["revenue"], r["units"], *thresholds, live=bool(r["live"]), stock=units)])
    return out


def action_rows(styles: list[list]) -> list[list]:
    """The ACTION sheet: only the styles to act on, by action (no stock, no sale, low ROI, boost), most spend first."""
    rank = {a: i for i, a in enumerate(ACTION_ORDER)}
    picked = [s for s in styles if s[-1]]
    return sorted(picked, key=lambda s: (rank.get(s[-1], 9), -(s[COL["SPEND"]] or 0)))


def wallet_days(balance: float | None, week: dict) -> float | None:
    """Days the paid wallet lasts at the last 7 days' average spend; None without a balance or spend."""
    per_day = week["spend"] / 7
    return round(balance / per_day, 1) if balance is not None and per_day > 0 else None


def rolling_roi(days: dict, day: date) -> float | None:
    """The 7 days up to `day`: revenue / spend from the sums."""
    w = add(v for k, v in days.items() if day - timedelta(days=6) <= k <= day)
    return round(w["revenue"] / w["spend"], 2) if w["spend"] else None


def campaign_order(c: dict) -> tuple:
    """Live campaigns first (most spend first), ended / expired ones last."""
    return (c.get("campaign_status") not in LIVE_CAMPAIGN, -flat(c["campaign_metrics"])["spend"])


def workbook(path: Path, data: list[dict], styles: list[list], checks: list[str], yday: date) -> Path:
    summary, daily, camps, places = [], [], [], []
    for d in data:
        w = d["wallet"]
        for label, m in (("YESTERDAY", d["yday"]), ("LAST 7 DAYS", d["week"]), ("MONTH TO DATE", d["month"])):
            row = _totals(**m)
            if label == "YESTERDAY" and not d["fresh"]:
                row[1] = row[2] = None
            summary.append([d["name"], label, *row, "revenue not updated past yesterday" if label == "YESTERDAY"
                            and not d["fresh"] else ""])
        left = wallet_days(ma.num(w.get("ro_balance")) if w else None, d["week"])
        summary.append([d["name"], "WALLET", ma.num(w.get("ro_balance")) if w else None, *[None] * 8,
                        (f"wallet balance; PLA credit {ma.num(w.get('fc_balance')):,.2f}"
                         + (f"; about {left} days left at the 7-day average spend" if left is not None else ""))
                        if w else "wallet not read"])
        for day in sorted(d["days"], reverse=True):
            row = _totals(**d["days"][day])
            if day == yday and not d["fresh"]:
                row[1] = row[2] = None
            daily.append([d["name"], day, *row, None if day == yday and not d["fresh"] else rolling_roi(d["days"], day)])
        for c in sorted(d["campaigns"], key=campaign_order):
            camps.append([d["name"], c.get("campaign_name"), c.get("campaign_status"), *_totals(**flat(c["campaign_metrics"]))])
        for p in d["placements"]:
            places.append([d["name"], p.get("placement_name"), *_totals(**flat(p["campaign_metrics"]))])
    note = [["Ad revenue = Myntra's attributed revenue (direct + indirect), not the net sale."],
            [f"Campaigns, placements and styles: {yday - timedelta(days=DAYS - 1):%d %b} - {yday:%d %b %Y}."],
            *[[c] for c in checks]]
    sheets = [
        ("ACTION", STYLE_HEAD, action_rows(styles)),
        ("SUMMARY", ["ACCOUNT", "PERIOD", *METRICS, "NOTE"], summary),
        ("DAILY", ["ACCOUNT", "DATE", *METRICS, "7-DAY ROI"], daily),
        ("STYLES", STYLE_HEAD, styles),
        ("CAMPAIGNS", ["ACCOUNT", "CAMPAIGN", "STATUS", *METRICS], camps),
        ("PLACEMENTS", ["ACCOUNT", "PLACEMENT", *METRICS], places),
    ]
    # owner, 11 Dec 2026: no PRODUCT (name) column, and no ACCOUNT column while one ad account spends (its name is
    # in CHECKS); with two or more ACCOUNT stays, so their rows never mix
    drop = {"PRODUCT"} | ({"ACCOUNT"} if len(data) == 1 else set())
    if len(data) == 1:
        note.insert(0, [f"Ad account: {data[0]['name']}"])
    sheets = [(name, [h for h in head if h not in drop],
               [[v for h, v in zip(head, row) if h not in drop] for row in rows]) for name, head, rows in sheets]
    myntra_shadow.rec(BOT).put("sheets", [*sheets, ("CHECKS", ["NOTE"], note)])
    return write_sheets(path, [*sheets, ("CHECKS", ["NOTE"], note)], header_format=ACCENT2_HEADER, freeze=True,
                        autofilter=True, auto_width=True, date_format="dd-mm-yyyy")


def _float(name: str, default: float) -> float:
    try:
        return float(env(name) or default)
    except ValueError:
        return default


def _money(v) -> str:
    return "-" if v is None else f"{v:,.0f}"


def summary_text(data: list[dict], styles: list[list], checks: list[str], yday: date) -> str:
    lines = [f"📣 <b>Myntra Ads</b> · {yday:%d %b %Y}"]
    for d in data:
        y, wk, mo = _totals(**d["yday"]), _totals(**d["week"]), _totals(**d["month"])
        avg = [v / 7 if isinstance(v, (int, float)) else None for v in wk]
        if not d["fresh"]:
            y[1] = y[2] = None
        roi = lambda r: "-" if r[2] is None else f"{r[2]:.2f}"  # noqa: E731
        cpc = lambda r: "-" if r[7] is None else f"{r[7]:.2f}"  # noqa: E731
        table = [f"{'':<6}{'Yday':>7}{'7d avg':>7}{'MTD':>8}",
                 f"{'Spend':<6}{_money(y[0]):>7}{_money(avg[0]):>7}{_money(mo[0]):>8}",
                 f"{'Rev':<6}{_money(y[1]):>7}{_money(avg[1]):>7}{_money(mo[1]):>8}",
                 f"{'ROI':<6}{roi(y):>7}{roi(wk):>7}{roi(mo):>8}",
                 f"{'Units':<6}{y[3]:>7}{wk[3] / 7:>7.1f}{mo[3]:>8}",
                 f"{'Clicks':<6}{y[5]:>7,}{wk[5] / 7:>7,.0f}{mo[5]:>8,}",
                 f"{'CPC':<6}{cpc(y):>7}{cpc(wk):>7}{cpc(mo):>8}"]
        w = d["wallet"]
        met = [c.get("campaign_name") for c in d["campaigns"] if c.get("campaign_status") == "DAILY_BUDGET_MET"]
        lines += ["", f"<b>{telegram.esc(d['name'])}</b>", "<pre>" + telegram.esc("\n".join(table)) + "</pre>"]
        if y[2] is not None and wk[2]:
            change = (y[2] - wk[2]) * 100 / wk[2]
            lines.append(("⚠️" if change <= -20 else "📈" if change >= 20 else "➖")
                         + f" Yesterday's ROI {y[2]:.2f} vs 7-day {wk[2]:.2f}: {change:+.0f}%")
        if w:
            bal = ma.num(w.get("ro_balance"))
            left = wallet_days(bal, d["week"])
            lines.append(f"💰 Wallet {bal:,.0f} · PLA credit {ma.num(w.get('fc_balance')):,.0f}"
                         + (f" · about {left:g} days left" if left is not None else ""))
            if left is not None and left <= 5:
                lines.append(f"   👉 Top up by {yday + timedelta(days=1 + int(left)):%d %b}")
        places = [(p.get("placement_name"), _totals(**flat(p["campaign_metrics"]))) for p in d["placements"]]
        places = [(n, t[2]) for n, t in places if t[2] is not None and t[0] >= 500]   # 500+ spent: a fair ROI
        if len(places) > 1:
            best, worst = max(places, key=lambda x: x[1]), min(places, key=lambda x: x[1])
            lines.append(telegram.esc(f"📍 Placements, {DAYS} days: best {best[0]} ROI {best[1]:.2f} · "
                                      f"worst {worst[0]} ROI {worst[1]:.2f}"))
        if met:
            lines.append(f"⏱ Daily budget met: {len(met)} campaign(s)")
        if d["cards"]:
            lines.append("💡 " + telegram.esc("; ".join(d["cards"][:3])))
    c = COL
    no_stock = [s for s in styles if s[-1] == "PAUSE: no stock"]
    pause = [s for s in styles if s[-1] == "PAUSE: no sale"]
    live_pause = [s for s in pause if s[c["LIVE IN"]]]
    check = [s for s in styles if s[-1].startswith("CHECK") and s[c["LIVE IN"]]]
    boost = [s for s in styles if s[-1].startswith("BOOST")]
    lines += ["", f"<b>Styles, last {DAYS} days</b>: {len(styles)}",
              f"⛔ No sale: {len(pause)} styles, spend {sum(s[c['SPEND']] for s in pause):,.0f}; "
              f"still live: {len(live_pause)}",
              f"⚠️ Low ROI, live: {len(check)} · 🚀 High ROI: {len(boost)}",
              "<i>Pause these (live, no sale; last spend date):</i>" if live_pause else ""]
    if no_stock:
        lines.insert(-3, f"📦 Ads live on styles with no stock: {len(no_stock)} - pause today: "
                     + telegram.esc(", ".join(str(s[c["STYLE ID"]]) for s in no_stock[:10]))
                     + (" ..." if len(no_stock) > 10 else ""))
    for s in live_pause[:8]:
        last = s[c["LAST SPEND DATE"]]
        lines.append(telegram.esc(f"  • {s[c['STYLE ID']]} {s[c['MASTER STYLE CODE']] or s[c['PRODUCT']][:20]}: "
                                  f"{s[c['SPEND']]:,.0f} spent, last {last:%d %b}" if last else
                                  f"  • {s[c['STYLE ID']]} {s[c['MASTER STYLE CODE']] or s[c['PRODUCT']][:20]}: "
                                  f"{s[c['SPEND']]:,.0f} spent, no spend in {LOOKBACK} days")
                     + telegram.esc(f"\n     {s[c['LIVE IN']][:60]}"))
    for s in boost[:3]:
        lines.append(telegram.esc(f"  🚀 {s[c['STYLE ID']]} {s[c['MASTER STYLE CODE']] or s[c['PRODUCT']][:24]}: "
                                  f"ROI {s[c['ROI']]}, {s[c['UNITS']]} sold"))
    if checks:
        lines += ["", "<b>Left out</b>"] + [telegram.esc("• " + c) for c in checks]
    lines += ["", f"📁 Drive: AGENT WORK / {' / '.join(FOLDER)} / {REPORT_NAME} (ACTION sheet: what to do today)"]
    return "\n".join(lines)


def run(args) -> int:
    with myntra_shadow.recording(BOT) as rec:
        return _run(args, rec)


def _record(rec, data: list[dict], master: dict, stock: dict, thresholds, yday: date, checks: list[str],
            styles: list[list], text: str) -> None:
    """Rust shadow (rust/docs/myntra.md): what the accounts gave (without the login object), the master / stock of
    their styles only, and what Python made."""
    if not rec.on:
        return
    ids = {s["id"] for d in data for s in d["styles"]}
    rec.put("yday", yday)
    rec.put("thresholds", list(thresholds))
    rec.put("master", [[i, {k: (master.get(i) or {}).get(k) for k in ("Brand", "MASTER STYLE CODE")}]
                       for i in sorted(ids) if i in master])
    rec.put("stock", [[i, stock[i]] for i in sorted(ids) if stock and i in stock])
    rec.put("data", [{**{k: v for k, v in d.items() if k not in ("acc", "days")},
                      "days": [[k, v] for k, v in d["days"].items()]} for d in data])
    rec.put("checks", checks)
    rec.put("styles", styles)
    rec.put("text", text)


def _run(args, rec) -> int:
    yday = date.today() - timedelta(days=1)
    thresholds = (_float("MYNTRA_ADS_MIN_ROI", 2.0), _float("MYNTRA_ADS_GOOD_ROI", 6.0),
                  _float("MYNTRA_ADS_NO_SALE_SPEND", 300.0))
    try:
        ads = ma.connect()
    except ma.SessionExpired as exc:
        if not args.no_telegram:
            telegram.send("🔐 <b>Myntra Ads login needed</b>\n" + telegram.esc(str(exc)) +
                          "\n\nSign in at advertising.myntra.com in Chrome, copy the Cookie header of any "
                          "spectrum-advertising-api call and run <code>python scripts/myntra/myntra_session.py ADS</code>.")
        raise
    checks: list[str] = []
    data = []
    for acc in ads.accounts:
        acc = ads.details(acc)
        got = collect(ads, acc, yday, checks)
        if got:
            data.append(got)
        else:
            log.info("%s: no ad spend in the last %d days", acc.name or acc.ad_account, DAYS)
    if not data:
        raise RuntimeError(f"no Myntra ad account spent anything in the last {DAYS} days")
    try:
        master = master_styles()
    except Exception as exc:  # noqa: BLE001 - the brand / style code columns stay empty, named
        master = {}
        checks.append(f"MasterSheet not read ({str(exc)[:80]}) - BRAND / MASTER STYLE CODE empty")
    stock = stock_by_style(date.today(), checks)
    styles = style_rows(data, master, thresholds, stock)
    path = workbook(output_dir("myntra_ads") / REPORT_NAME, data, styles, checks, yday)
    if not args.no_upload:
        from ..core.drive import agent_folder
        agent_folder(*FOLDER, create=True).put(path, XLSX)
    text = summary_text(data, styles, checks, yday)
    _record(rec, data, master, stock, thresholds, yday, checks, styles, text)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
        telegram.send_document(path, f"<b>{REPORT_NAME}</b>")
    dashboard.publish("myntra_ads", {
        "date": yday, "checks": checks,
        "accounts": [{"name": d["name"], "fresh": d["fresh"],
                      "yesterday": dict(zip(METRICS, _totals(**d["yday"]))),
                      "week": dict(zip(METRICS, _totals(**d["week"]))),
                      "month": dict(zip(METRICS, _totals(**d["month"]))),
                      "wallet": ma.num(d["wallet"].get("ro_balance")) if d["wallet"] else None,
                      "pla_credit": ma.num(d["wallet"].get("fc_balance")) if d["wallet"] else None} for d in data],
        "styles": {"total": len(styles), "pause": sum(1 for s in styles if s[-1] == "PAUSE: no sale"),
                   "pause_live": sum(1 for s in styles if s[-1] == "PAUSE: no sale" and s[COL["LIVE IN"]]),
                   "pause_spend": round(sum(s[COL["SPEND"]] for s in styles if s[-1] == "PAUSE: no sale"), 2),
                   "no_stock": sum(1 for s in styles if s[-1] == "PAUSE: no stock"),
                   "low_roi": sum(1 for s in styles if s[-1].startswith("CHECK")),
                   "boost": sum(1 for s in styles if s[-1].startswith("BOOST"))}})
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py myntra-ads", description="Myntra Ads report: spend, revenue, ROI per style")
    p.add_argument("--no-upload", action="store_true", help="keep the report in output/myntra_ads only")
    p.add_argument("--no-telegram", action="store_true", help="print the summary instead of sending it")
    return run_bot("Myntra Ads report", p, run, argv, key="myntra_ads")
