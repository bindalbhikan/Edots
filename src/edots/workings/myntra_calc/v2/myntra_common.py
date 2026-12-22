"""Shared helpers for the Myntra pricing toolkit (any seller account).

Nothing account-specific lives here: every value comes from the account's config.json,
its input files, the portal scan file or the logistics rate-card PDF.
"""
import csv
import datetime as dt
import glob
import json
import os
import re
import zipfile

import openpyxl
from openpyxl.styles import Font, PatternFill


# ---------------------------------------------------------------- config / paths
def load_config(account_dir):
    path = os.path.join(account_dir, "config.json")
    with open(path, encoding="utf-8") as f:
        cfg = json.load(f)
    cfg["_account_dir"] = os.path.abspath(account_dir)
    cfg["_today"] = dt.date.today()
    return cfg


def resolve(cfg, key, required=True):
    """Path from config (relative to account folder, glob allowed -> newest file)."""
    pattern = cfg.get(key)
    if not pattern:
        if required:
            raise SystemExit(f"config.json: '{key}' missing")
        return None
    full = os.path.join(cfg["_account_dir"], pattern)
    hits = sorted(glob.glob(full), key=os.path.getmtime)
    if not hits:
        if required:
            raise SystemExit(f"'{key}': no file matches {full}")
        return None
    return hits[-1]


CALC_SHEETS = ("TP TO SP", "SP TO TP", "Parameter", "Parameter1", "_Calc_Config")


def find_calculator(cfg, required=True):
    """Newest file matching calculator_file that really is the calculator (has its sheets)."""
    full = os.path.join(cfg["_account_dir"], cfg.get("calculator_file", "input/*.xlsx"))
    for path in sorted(glob.glob(full), key=os.path.getmtime, reverse=True):
        if os.path.basename(path).startswith("~$"):
            continue
        try:
            names = openpyxl.load_workbook(path, read_only=True).sheetnames
        except Exception:
            continue
        if all(s in names for s in CALC_SHEETS):
            return path
    if required:
        raise SystemExit(f"calculator_file: no workbook with sheets {CALC_SHEETS} matches {full}")
    return None


_EMPTY_CELL = re.compile(rb'<c r="([A-Z]+)\d+"(?: [\w:]+="[^"]*")*\s*/>')
_ANY_CELL = re.compile(rb'<c r="([A-Z]+)\d+"(?:\s[^>]*?)?(?<!/)>(?!</c>)')


def _col_index(letters):
    n = 0
    for ch in letters:
        n = n * 26 + ch - 64
    return n


def _stream_rows(src):
    """Yield chunks of a worksheet XML that always end on a row boundary."""
    buf = b""
    while True:
        chunk = src.read(16 << 20)
        buf += chunk
        cut = buf.rfind(b"</row>") + 6 if chunk else len(buf)
        if cut > 5:
            yield buf[:cut]
            buf = buf[cut:]
        if not chunk:
            break


def compact_copy(path, tmp_dir, min_mb=40):
    """Excel sometimes stores millions of empty, formatted cells right of the data (whole-row formatting),
    which makes the file too big for openpyxl. Returns a copy without the empty cells right of the last
    column that has a value or formula (nothing with content is dropped), or `path` when not needed."""
    with zipfile.ZipFile(path) as z:
        big = [i.filename for i in z.infolist()
               if i.filename.startswith("xl/worksheets/sheet") and i.file_size > min_mb << 20]
        if not big:
            return path, []
        last = {}
        for name in big:  # pass 1: right-most column that has content
            m = 0
            with z.open(name) as f:
                for part in _stream_rows(f):
                    for c in _ANY_CELL.finditer(part):
                        m = max(m, _col_index(c.group(1)))
            last[name] = m
        out = os.path.join(tmp_dir, "_compact_" + os.path.basename(path))
        dropped = []
        with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as w:
            for info in z.infolist():
                if info.filename not in big:
                    w.writestr(info, z.read(info.filename))
                    continue
                limit, n = last[info.filename], [0]

                def keep(mm, limit=limit, n=n):
                    if _col_index(mm.group(1)) > limit:
                        n[0] += 1
                        return b""
                    return mm.group(0)

                with z.open(info.filename) as f, w.open(info.filename, "w", force_zip64=True) as dst:
                    for part in _stream_rows(f):
                        part = _EMPTY_CELL.sub(keep, part)
                        part = re.sub(rb' spans="[^"]*"', b"", part)
                        part = re.sub(rb'<dimension ref="[^"]*"/>', b"", part)
                        dst.write(part)
                dropped.append((info.filename, n[0], limit))
    return out, dropped


def output_path(cfg, key, default_pattern):
    pattern = cfg.get(key, default_pattern)
    name = pattern.format(seller_id=cfg.get("seller_id", ""), date=cfg["_today"].isoformat())
    out_dir = os.path.join(cfg["_account_dir"], cfg.get("output_dir", "output"))
    os.makedirs(out_dir, exist_ok=True)
    return os.path.join(out_dir, name)


# ---------------------------------------------------------------- styles csv
def _find_col(header, *needles):
    norm = [h.strip().lower() for h in header]
    for n in needles:
        for i, h in enumerate(norm):
            if n in h:
                return i
    raise SystemExit(f"styles file: no column containing any of {needles} in {header}")


def read_styles(path):
    """[(brand, category, style_id)] - columns found by name (brand / article|category / style)."""
    with open(path, newline="", encoding="utf-8-sig") as f:
        rows = list(csv.reader(f))
    hdr = rows[0]
    bi, ci, si = _find_col(hdr, "brand"), _find_col(hdr, "article", "category"), _find_col(hdr, "style")
    out = []
    for r in rows[1:]:
        if len(r) > max(bi, ci, si) and r[bi].strip() and r[si].strip():
            out.append((r[bi].strip(), r[ci].strip(), int(float(r[si]))))
    return out


# ---------------------------------------------------------------- segments
def parse_segments(text):
    if not text:
        return []
    out = []
    for part in text.split(","):
        x, v = part.split(":")
        out.append((float(x), float(v)))
    return sorted(out)


def value_at(segs, x, default=None):
    if not segs:
        return default
    v = segs[0][1]
    for start, val in segs:
        if x >= start:
            v = val
    return v


def combine(a, b, fn):
    """Point-wise combination of two step functions -> segments."""
    xs = sorted({x for x, _ in a} | {x for x, _ in b})
    out = []
    for x in xs:
        v = fn(value_at(a, x, 0), value_at(b, x, 0))
        if not out or out[-1][1] != v:
            out.append((x, v))
    return out


# ---------------------------------------------------------------- portal scan file
def read_portal(path):
    """Scan file written by portal_scan_console.js -> (meta, {(brand, category): entry})."""
    meta, data = {}, {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            if line.startswith("#"):
                for kv in line[1:].split():
                    if "=" in kv:
                        k, v = kv.split("=", 1)
                        meta[k] = v
                continue
            rec = dict(p.split("=", 1) for p in line.split("|"))
            e = {
                "brand": rec["brand"], "category": rec["category"], "gender": rec.get("gender") or "",
                "style": rec.get("style"), "level": rec.get("level") or None, "status": rec.get("status", ""),
                "C": parse_segments(rec.get("C")), "F": parse_segments(rec.get("F")),
                "I": parse_segments(rec.get("I")), "J": parse_segments(rec.get("J")),
                "G": parse_segments(rec.get("G")),
            }
            data[(e["brand"], e["category"])] = e
    return meta, data


def read_anchors(path):
    """portal_anchors_<seller>_<date>.txt -> (meta, incentive anchors, tp records).

    incentive: [{style, brand, settlement, tolerance, optin, updated}] - the incentivised rate card applies only
      while List Price <= Anchor Price x (1 + tolerance / 100); Anchor Price = List Price at which the
      settlement WITH incentive equals `settlement` (see CalcModel.anchor_price).
    tp: [{style, brand, settlement, start, end, cohort, optin, commission, fixed_fee}] - the style's TP rate card
      (commission fraction and fixed fee Rs, both incl GST) applies while the gross settlement is <= the highest
      TP settlement valid on the date."""
    meta, inc, tp = {}, [], []
    if not path:
        return meta, inc, tp
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            if line.startswith("#"):
                for kv in line[1:].split():
                    if "=" in kv:
                        k, v = kv.split("=", 1)
                        meta[k] = v
                continue
            rec = dict(p.split("=", 1) for p in line.split("|"))
            if rec.get("type") == "tp":
                gst_def = 1.18
                com = rec.get("commission")
                fee = rec.get("fixedfee")
                tp.append({"style": int(rec["style"]), "brand": rec.get("brand", ""),
                           "settlement": float(rec["settlement"]), "start": to_date(rec["from"]),
                           "end": to_date(rec["to"]).replace(hour=23, minute=59, second=59),
                           "cohort": rec.get("cohort", ""), "optin": rec.get("optin") == "1",
                           "commission": float(com) / 100 if com not in (None, "", "null") else 0.0,
                           "fixed_fee": float(fee) if fee not in (None, "") else
                           float(meta.get("tp_fixed_fee", 3)) * gst_def})
            else:
                inc.append({"style": int(rec["style"]), "brand": rec.get("brand", ""),
                            "settlement": float(rec["settlement"]), "tolerance": float(rec.get("tolerance") or 0.5),
                            "optin": rec.get("optin") == "1", "updated": rec.get("updated", "")[:10]})
    return meta, inc, tp


def read_charges(path):
    """eDots, 22 Dec 2026: portal_charges_<seller>_<date>.txt -> {style: {charge: (share of the Sell Price, fixed Rs)}}, incl
    GST: what Myntra takes off that style's settlement beyond commission and fixed fee. {} = read, no such charge."""
    out = {}
    if path:
        with open(path, encoding="utf-8") as f:
            for line in f:
                if line.strip() and not line.startswith("#"):
                    style, *part = line.strip().split("|")
                    mine = out.setdefault(int(style), {})
                    if part:
                        mine[part[0]] = (float(part[1]), float(part[2]))
    return out


def read_limits(path):
    """eDots, 22 Dec 2026: portal_limits_<seller>_<date>.txt -> {style: highest List Price with the incentive}, measured on
    the portal; 9999 = no limit."""
    if not path:
        return {}
    with open(path, encoding="utf-8") as f:
        return {int(a): float(b) for a, b in (ln.strip().split("|") for ln in f if ln.strip() and not ln.startswith("#"))}


def extra_of(parts):
    """All of a style's charges together: (share, fixed Rs)."""
    return sum(s for s, _ in parts.values()), sum(f for _, f in parts.values())


def tp_limits(tp, day):
    """style -> (TP settlement, commission, fixed fee) the portal uses on `day`: of the windows that contain the
    day, the latest-starting event wins (a newer event overrides a long-running one); within it the highest
    TP settlement (All / East cohort)."""
    best = {}
    for t in tp:
        if t["start"].date() <= day <= t["end"].date():
            k = (t["start"], t["settlement"])
            if t["style"] not in best or k > best[t["style"]][0]:
                best[t["style"]] = (k, (t["settlement"], t["commission"], t["fixed_fee"]))
    return {s: v for s, (_k, v) in best.items()}


# ---------------------------------------------------------------- calculator model (same math as the sheets)
def _table(ws, name):
    first, last = ws.tables[name].ref.split(":")
    rows = [[c.value for c in r] for r in ws[first:last]]
    return [str(h) for h in rows[0]], rows[1:]


def _threshold(label):
    s = str(label)
    return float("inf") if s.endswith("+") else float(s)


def _first_index(x, thresholds):
    for i, t in enumerate(thresholds):
        if x < t:
            return i
    return len(thresholds) - 1


class CalcModel:
    """Settlement math of the calculator, read from its Parameter / Parameter1 / Parameter Incentive tables:
    GT by List Price, slab by Sell Price, Comm % / Fixed Fee = standard - active incentive."""

    def __init__(self, wb, gst):
        p1, par, pi = wb["Parameter1"], wb["Parameter"], wb["Parameter Incentive"]
        self.gst = gst
        self.mode = str(pi["B1"].value or "")
        d = pi["B2"].value
        self.pdate = d.date() if isinstance(d, dt.datetime) else dt.date.today()  # =TODAY() formula
        c_hdr, c_rows = _table(p1, "Commission")
        self.slot_thr = [_threshold(s) for s in c_hdr[5:c_hdr.index("Royalty")]]
        g_hdr, g_rows = _table(par, "GT_Charges")
        self.gt_thr = [_threshold(s) for s in g_hdr[5:]]
        by_key = lambda rows: {(r[0], r[1]): r for r in rows}  # noqa: E731
        self.com, self.ff, self.gt = by_key(c_rows), by_key(_table(p1, "Fixed_Fee")[1]), by_key(g_rows)
        self.icom = by_key(_table(pi, "Incentive_Commission")[1])
        self.iff = by_key(_table(pi, "Incentive_Fixed_Fee")[1])

    def __contains__(self, key):
        return key in self.com

    def _inc(self, row, slot):
        if row is None or self.mode != "Incentivised":
            return 0
        start = row[4].date() if isinstance(row[4], dt.datetime) else None
        end = row[5].date() if isinstance(row[5], dt.datetime) else None
        if (start and start > self.pdate) or (end and end < self.pdate):
            return 0
        return row[6 + slot] or 0

    def slot_rates(self, key, slot):
        """-> (standard commission, standard fee, net commission, net fee) of a slab, excl GST."""
        cs, fs = self.com[key][5 + slot] or 0, self.ff[key][5 + slot] or 0
        return cs, fs, cs - self._inc(self.icom.get(key), slot), fs - self._inc(self.iff.get(key), slot)

    def gt_at(self, key, lp):
        return self.gt[key][5 + _first_index(lp, self.gt_thr)] or 0

    def parts(self, key, lp):
        """-> (GT, Sell Price, commission excl GST, fixed fee excl GST) with the incentive applied."""
        g = self.gt_at(key, lp)
        sell = lp - g
        _cs, _fs, c, f = self.slot_rates(key, _first_index(sell, self.slot_thr))
        return g, sell, c, f

    def standard(self, key, lp):
        g = self.gt_at(key, lp)
        cs, fs, _c, _f = self.slot_rates(key, _first_index(lp - g, self.slot_thr))
        return cs, fs

    def settlement(self, key, lp, max_lp=None, tp_limit=None, tp=None, extra=(0, 0)):
        """Desired Gross Settlement at List Price lp. TP rate card (tp = (commission, fixed fee) incl GST) while
        that settlement is <= tp_limit; else incentive only while lp <= max_lp (style anchor); else standard."""
        g, sell, c, f = self.parts(key, lp)
        if tp_limit is not None and tp is not None:
            s_tp = sell * (1 - tp[0] - extra[0]) - tp[1] - extra[1]
            if s_tp <= tp_limit + 1e-9:
                return s_tp
        if max_lp is not None and lp > max_lp:
            c, f = self.standard(key, lp)
        return sell - (sell * c + f) * self.gst - sell * extra[0] - extra[1]  # extra: the style's own charges (eDots)

    def list_price_for(self, key, settlement, max_lp=None, tp_limit=None, tp=None, extra=(0, 0)):
        """List Price (not rounded) the portal works out for a gross settlement: the lowest price, over every
        GT band and slab, whose own rates give exactly that settlement (portal then rounds it down)."""
        gts = [g or 0 for g in self.gt[key][5:5 + len(self.gt_thr)]]
        if tp_limit is not None and tp is not None and settlement <= tp_limit + 1e-9:
            ex = (settlement + tp[1] + extra[1]) / (1 - tp[0] - extra[0])
            for g, thr in zip(gts, self.gt_thr):
                if ex + g < thr:
                    return ex + g
            return ex + gts[-1]
        best = None
        for i, (g, thr) in enumerate(zip(gts, self.gt_thr)):
            band_lo = self.gt_thr[i - 1] if i else 0
            for k, s_hi in enumerate(self.slot_thr):
                s_lo = self.slot_thr[k - 1] if k else 0
                cs, fs, cn, fn = self.slot_rates(key, k)
                for net, c, f in ((True, cn, fn), (False, cs, fs)):
                    ex = (settlement + f * self.gst + extra[1]) / (1 - c * self.gst - extra[0])
                    lp = ex + g
                    if not (s_lo <= ex < s_hi and band_lo <= lp < thr):
                        continue
                    if net and max_lp is not None and lp > max_lp:
                        continue
                    if not net and (max_lp is None or lp <= max_lp):
                        continue
                    best = lp if best is None else min(best, lp)
        if best is None:  # no slab / GT band gives exactly this settlement: first price that reaches it
            for lp in range(1, 10000):
                if self.settlement(key, lp, max_lp, extra=extra) >= settlement:
                    return lp
        return best

    def anchor_price(self, key, settlement, top=10000, extra=(0, 0)):
        """Lowest List Price (not rounded) whose settlement with incentive reaches `settlement`."""
        prev = None
        for lp in range(1, top):
            if self.settlement(key, lp, extra=extra) >= settlement:
                g, _sell, c, f = self.parts(key, lp)
                exact = (settlement + f * self.gst + extra[1]) / (1 - c * self.gst - extra[0]) + g
                return round(max(exact, prev if prev is not None else exact), 2)
            prev = lp
        return None


# ---------------------------------------------------------------- logistics rate card PDF
class ReturnFees:
    """Reverse-logistics table of the Myntra logistics rate card PDF."""

    ROW = re.compile(
        r"(Any Other Level|Level\s+(\d+)(?:\s*-\s*(\d+))?)\s+(\d+)\s+(\d+)\s+(\d+)"
        r"(?:\s+(?:Same as Level\s+(\d+)|(\d+)(?!\s*\d)))?")

    def __init__(self, pdf_path):
        # eDots: the project's PDF reader (pypdfium2) in place of pypdf: the same Return Fee rows on every rate card
        # PDF of the owner's accounts (checked 8 Dec 2026)
        import pypdfium2
        text = "\n".join(p.get_textpage().get_text_range() for p in pypdfium2.PdfDocument(pdf_path))
        # eDots: the 1 Nov 2026 card's layout written as the 13 Apr 2026 card's, which the lines below read (the same
        # fees): "Reverse Logistics Charges" for "Return Fee", "6–47" for "6-47", "1,191" for "1191", "Old Level 10"
        # for "10"
        text = re.sub(r"Reverse Logistics Charges", "Return Fee", text)
        text = text.replace("–", "-")
        text = re.sub(r"(?<=\d),(?=\d{3}\b)", "", text)
        text = re.sub(r"Old Level\s+(\d+)", r"\1", text)
        start = text.find("Return Fee")
        if start < 0:
            raise SystemExit(f"{pdf_path}: 'Return Fee' table not found")
        end_m = re.search(r"Air\s*shipping|Pick\s*&\s*Pack", text[start:], re.I)
        section = text[start:start + end_m.start()] if end_m else text[start:start + 3000]
        self.rows = []
        for m in self.ROW.finditer(section):
            label, lo, hi, L, Z, N, same, remark = m.groups()
            self.rows.append(dict(any=label.startswith("Any"), lo=int(lo) if lo else None,
                                  hi=int(hi or lo) if lo else None, fee=(int(L), int(Z), int(N)),
                                  same=int(same) if same else None, remark=int(remark) if remark else None))
        if not self.rows:
            raise SystemExit(f"{pdf_path}: could not read Return Fee rows")
        self.source = os.path.basename(pdf_path)

    def table(self):
        """Rows for the calculator's Return_Fee table: [(label, L, Z, N)]."""
        out = []
        for r in self.rows:
            if r["any"]:
                out.append(("Any Other Level", *r["fee"]))
            elif r["same"] is None and r["lo"] == r["hi"]:
                out.append((f"Level {r['remark'] or r['lo']}", *r["fee"]))
        return out

    def label_for(self, portal_level):
        if portal_level in (None, ""):
            return ""
        lvl = int(portal_level)
        for r in self.rows:
            if not r["any"] and r["lo"] <= lvl <= r["hi"]:
                if r["same"]:
                    return f"Level {r['same']}"
                return f"Level {r['remark'] or r['lo']}"
        return "Any Other Level"

    def fee_for(self, label):
        for lab, *fee in self.table():
            if lab == label:
                return fee
        return [None, None, None]


# ---------------------------------------------------------------- rate card export (Rate Card Search download)
def read_rate_card_export(path, gst):
    """Commission / Fixed Fee / Seller Marketing sheets of the portal rate-card export.

    Returns dict (brand, category) -> {C: [(lower, pct incl GST)], F: [(lower, fixed fee incl GST)],
    FI: [(lower, incentive excl GST)], com/ff/mkt: (start, end), mkt_pct, mkt_basis, ff_incentive}
    """
    out = {}
    if not path:
        return out
    wb = openpyxl.load_workbook(path, read_only=True)

    def rows(sheet):
        if sheet not in wb.sheetnames:
            return []
        it = wb[sheet].iter_rows(values_only=True)
        hdr = next(it)
        return [dict(zip(hdr, r)) for r in it if any(v is not None for v in r)]

    for r in rows("Commission"):
        e = out.setdefault((r["Brand"], r["Article Type"]), {})
        e.setdefault("C", []).append((float(r["Lower Limit"]), float(r["Commission Percentage"])))
        e["com"] = (r.get("Term Start"), r.get("Term End"))
    for r in rows("Fixed Fee"):
        e = out.setdefault((r["Brand"], r["Article Type"]), {})
        inc = float(r.get("Incentive Value") or 0)
        e.setdefault("F", []).append((float(r["Lower Limit"]), float(r["Fixed Fee"]) * gst))
        e.setdefault("FI", []).append((float(r["Lower Limit"]), inc))
        e["ff"] = (r.get("Term Start"), r.get("Term End"))
        e["ff_incentive"] = max(e.get("ff_incentive", 0), inc)
    for r in rows("Seller Marketing"):
        e = out.setdefault((r["Brand"], r["Article Type"]), {})
        e["mkt"] = (r.get("Term Start"), r.get("Term End"))
        e["mkt_pct"] = float(r["contributionPercentage"]) / 100
        e["mkt_basis"] = r.get("Contribution Basis")
    for e in out.values():
        for k in ("C", "F", "FI"):
            if k in e:
                e[k].sort()
    return out


def read_brand_types(paths):
    """brand (lower case) -> 'INTERNAL' (Myntra-owned / MFB) or 'EXTERNAL' (seller-owned), from the
    brandType column of the Seller Marketing sheet. Later paths win."""
    types = {}
    for path in paths:
        try:
            wb = openpyxl.load_workbook(path, read_only=True)
        except Exception:
            continue
        if "Seller Marketing" not in wb.sheetnames:
            continue
        it = wb["Seller Marketing"].iter_rows(values_only=True)
        hdr = list(next(it, []))
        if "Brand" not in hdr or "brandType" not in hdr:
            continue
        bi, ti = hdr.index("Brand"), hdr.index("brandType")
        for r in it:
            if r[bi] and r[ti]:
                types[str(r[bi]).strip().lower()] = str(r[ti]).strip().upper()
    return types


def to_date(v):
    if v in (None, ""):
        return None
    if isinstance(v, dt.datetime):
        return v
    return dt.datetime.strptime(str(v)[:10], "%Y-%m-%d")


# ---------------------------------------------------------------- theme (taken from the calculator itself)
class Theme:
    """Header colours of the calculator template, so every added sheet looks the same."""

    def __init__(self, wb, cfg):
        hdr_fill, hdr_font, table_style = None, None, None
        for ws in wb.worksheets:
            for t in ws.tables.values():
                cell = ws[t.ref.split(":")[0]]
                if cell.fill and cell.fill.fill_type == "solid":
                    hdr_fill, hdr_font = cell.fill.fgColor.rgb, cell.font
                table_style = t.tableStyleInfo.name if t.tableStyleInfo else None
                if hdr_fill:
                    break
            if hdr_fill:
                break
        th = cfg.get("theme", {})
        self.header_rgb = th.get("header_fill") or (hdr_fill[-6:] if hdr_fill else "1F4E78")
        self.header_font_rgb = th.get("header_font") or (
            hdr_font.color.rgb[-6:] if hdr_font is not None and hdr_font.color is not None
            and isinstance(hdr_font.color.rgb, str) else "FFFFFF")
        self.table_style = th.get("table_style") or table_style or "TableStyleLight9"
        self.font_name = hdr_font.name if hdr_font is not None else None
        self.flag_rgb = th.get("flag_fill") or self.tint(0.82)

    def tint(self, amount):
        r, g, b = (int(self.header_rgb[i:i + 2], 16) for i in (0, 2, 4))
        mix = lambda c: int(c + (255 - c) * amount)
        return f"{mix(r):02X}{mix(g):02X}{mix(b):02X}"

    @property
    def header_fill(self):
        return PatternFill("solid", fgColor=self.header_rgb)

    @property
    def header_font(self):
        return Font(bold=True, color=self.header_font_rgb, name=self.font_name)

    @property
    def flag_fill(self):
        return PatternFill("solid", fgColor=self.flag_rgb)

    def fill(self, amount):
        return PatternFill("solid", fgColor=self.tint(amount))

    @property
    def accent_font(self):
        return Font(bold=True, color=self.header_rgb, name=self.font_name)
