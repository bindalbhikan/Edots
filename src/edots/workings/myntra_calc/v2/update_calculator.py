"""Update a Myntra pricing calculator (TP TO SP / SP TO TP template) for ANY seller account.

    python tools/update_calculator.py accounts/<seller_id>

Reads everything from accounts/<seller_id>/config.json:
  calculator_output       FINAL calculator in output/ - updated in place, previous copy -> output/history/
  calculator_template     new-format base template, used only when the final calculator does not exist yet
  styles_file            BRAND NAME, ARTICLE TYPE, STYLE ID  (one style per Brand + Category)
  portal_data_file        portal_slabs_<seller>_<date>.txt from tools/portal_scan_console.js
  rate_card_export_file   portal "Rate Card Search" export (Commission / Fixed Fee / Seller Marketing)  [optional]
  logistics_rate_card_pdf Myntra "Forward and Reverse Logistics" rate card PDF (Return Fee table)
  portal_anchors_file     portal_anchors_<seller>_<date>.txt from tools/portal_scan_console.js  [optional]
                          (default portal_data/portal_anchors_*.txt) - per-style incentive anchor
Writes output/<calculator_output> + output/logs/update_log_<date>.txt
"""
import datetime as dt
import glob
import os
import re
import sys
from copy import copy

import openpyxl
from openpyxl.comments import Comment
from openpyxl.formatting.rule import FormulaRule
from openpyxl.formula.translate import Translator
from openpyxl.styles import Alignment, Border, Font, Side
from openpyxl.utils import get_column_letter
from openpyxl.workbook.defined_name import DefinedName
from openpyxl.worksheet.datavalidation import DataValidation
from openpyxl.worksheet.formula import ArrayFormula
from openpyxl.worksheet.table import Table, TableColumn, TableFormula, TableStyleInfo

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from myntra_common import (CalcModel, Theme, _table, ReturnFees, combine, compact_copy, find_calculator, load_config, output_path,  # noqa: E402
                           read_anchors, read_brand_types, read_charges, read_limits, extra_of, read_portal, read_rate_card_export, read_styles, resolve,
                           to_date, value_at)

if len(sys.argv) < 2:
    raise SystemExit(__doc__)
cfg = load_config(sys.argv[1])
GST = 1 + float(cfg.get("gst_rate", 0.18))
log = []

# final calculator lives in output/ (fixed name) and is updated in place; the base template is used
# only the first time for a new account. The previous version is copied to output/history/ first.
DST = output_path(cfg, "calculator_output", "Calculator {seller_id}.xlsx")
if os.path.exists(DST) and find_calculator({**cfg, "calculator_file": os.path.relpath(DST, cfg["_account_dir"])}, False):
    SRC = DST
else:
    SRC = find_calculator({**cfg, "calculator_file": cfg.get("calculator_template", "")})
styles = read_styles(resolve(cfg, "styles_file"))
meta, portal = read_portal(resolve(cfg, "portal_data_file"))
rate_file = resolve(cfg, "rate_card_export_file", required=False)
rc = read_rate_card_export(rate_file, GST)
fees = ReturnFees(resolve(cfg, "logistics_rate_card_pdf"))
cfg.setdefault("portal_anchors_file", "portal_data/portal_anchors_*.txt")
anchor_file = resolve(cfg, "portal_anchors_file", required=False)
anchor_meta, anchors, tp_recs = read_anchors(anchor_file)
cfg.setdefault("portal_charges_file", "portal_data/portal_charges_*.txt")
charges = read_charges(resolve(cfg, "portal_charges_file", required=False))  # eDots: Myntra's charges of each style
cfg.setdefault("portal_limits_file", "portal_data/portal_limits_*.txt")
limits = read_limits(resolve(cfg, "portal_limits_file", required=False))  # eDots: style -> measured incentive limit
charge_names = sorted({n for parts in charges.values() for n in parts} | {"Collection Cost"})
charge_fixed = {n for parts in charges.values() for n, (_s, f) in parts.items() if f}  # those with a rupee part

# royalty only on Myntra-owned (MFB) brands: brandType INTERNAL in the rate card export. Other accounts'
# exports fill brands missing here; config mfb_brands / owned_brands override everything.
_others = [p for p in glob.glob(os.path.join(cfg["_account_dir"], "..", "*", "input", "myntra_commission_*.xlsx"))
           if not rate_file or os.path.abspath(p) != os.path.abspath(rate_file)]
brand_types = read_brand_types(sorted(_others, key=os.path.getmtime) + ([rate_file] if rate_file else []))
brand_types.update({b.strip().lower(): "INTERNAL" for b in cfg.get("mfb_brands", [])})
brand_types.update({b.strip().lower(): "EXTERNAL" for b in cfg.get("owned_brands", [])})


def is_mfb(brand):
    return brand_types.get(str(brand).strip().lower()) == "INTERNAL"

import tempfile  # noqa: E402

_load, _dropped = compact_copy(SRC, tempfile.gettempdir())
wb = openpyxl.load_workbook(_load)
if _load != SRC:
    os.remove(_load)
for _part, _n, _col in _dropped:
    if _n:
        log.append(f"Removed {_n} empty formatted cells right of column {get_column_letter(_col)} ({_part})")
theme = Theme(wb, cfg)
for need in ("TP TO SP", "SP TO TP", "Parameter", "Parameter1", "_Calc_Config"):
    if need not in wb.sheetnames:
        raise SystemExit(f"{SRC}: sheet '{need}' missing - not the pricing calculator template")
tp, sp, par, p1, cc = (wb[s] for s in ("TP TO SP", "SP TO TP", "Parameter", "Parameter1", "_Calc_Config"))
tp_table, sp_table = next(iter(tp.tables.values())), next(iter(sp.tables.values()))
TP, SPT = tp_table.displayName, sp_table.displayName

# ---------------------------------------------------------------- keys + existing royalty / marketing
def table_rows(ws, table):
    first, last = table.ref.split(":")
    c1, r1 = openpyxl.utils.cell.coordinate_from_string(first)
    c2, r2 = openpyxl.utils.cell.coordinate_from_string(last)
    hdr = [ws.cell(r1, c).value for c in range(openpyxl.utils.column_index_from_string(c1),
                                                openpyxl.utils.column_index_from_string(c2) + 1)]
    for r in range(r1 + 1, r2 + 1):
        yield dict(zip(hdr, (ws.cell(r, c).value for c in range(openpyxl.utils.column_index_from_string(c1),
                                                                 openpyxl.utils.column_index_from_string(c2) + 1))))


old_extra = {}
if "Commission" in p1.tables:
    for row in table_rows(p1, p1.tables["Commission"]):
        if row.get("Brand"):
            old_extra[(row["Brand"], row["Article Type"])] = (row.get("Royalty"), row.get("Marketing"))

genders = {}
for (b, c), e in portal.items():
    if e["gender"]:
        genders.setdefault(b, e["gender"])
keys = []
for b, c, _sid in styles:
    e = portal.get((b, c), {})
    g = e.get("gender") or genders.get(b) or cfg.get("default_gender", "")
    if (b, c, g) not in keys:
        keys.append((b, c, g))
keys.sort()
removed = sorted(f"{b}-{c}" for b, c in old_extra if (b, c) not in {(k[0], k[1]) for k in keys})


# ---------------------------------------------------------------- first run: style rows from the styles file
def prefill_rows(ws, table):
    """Empty calculator (new account): one row per styles-file entry (Style id, Brand, Category, Gender).
    Grows the table and copies the last row's formulas/format down. Never touches a table that has rows."""
    first, last = table.ref.split(":")
    c1, r1 = openpyxl.utils.cell.coordinate_from_string(first)
    c2, r2 = openpyxl.utils.cell.coordinate_from_string(last)
    ci1, ci2 = openpyxl.utils.column_index_from_string(c1), openpyxl.utils.column_index_from_string(c2)
    hdr = {str(ws.cell(r1, c).value or "").strip().lower(): c for c in range(ci1, ci2 + 1)}
    need = {k: hdr.get(k) for k in ("style id", "brand", "category", "gender")}
    if not all(need.values()) or any(ws.cell(r, need["style id"]).value not in (None, "") for r in range(r1 + 1, r2 + 1)):
        return 0
    rows = []
    for b, c, sid in styles:
        e = portal.get((b, c), {})
        rows.append((int(sid) if str(sid).isdigit() else sid, b, c,
                     e.get("gender") or genders.get(b) or cfg.get("default_gender", "")))
    src = r2
    for r in range(r2 + 1, r1 + len(rows) + 1):
        for c in range(ci1, ci2 + 1):
            s, d = ws.cell(src, c), ws.cell(r, c)
            v = s.value
            if isinstance(v, str) and v.startswith("="):
                v = Translator(v, origin=s.coordinate).translate_formula(d.coordinate)
            d.value = v
            if s.has_style:
                d._style = copy(s._style)
        if ws.row_dimensions[src].height:
            ws.row_dimensions[r].height = ws.row_dimensions[src].height
    new_last = max(r2, r1 + len(rows))
    table.ref = f"{c1}{r1}:{c2}{new_last}"
    if table.autoFilter is not None:
        table.autoFilter.ref = table.ref
    for i, vals in enumerate(rows):
        for k, v in zip(("style id", "brand", "category", "gender"), vals):
            ws.cell(r1 + 1 + i, need[k], v)
    return len(rows)


prefilled = {ws.title: prefill_rows(ws, t) for ws, t in ((tp, tp_table), (sp, sp_table))}

# ---------------------------------------------------------------- merge rate card file + portal per key
data, source = {}, {}
for b, c, g in keys:
    e = portal.get((b, c))
    f = rc.get((b, c), {})
    d = {"level": e["level"] if e else None, "status": e["status"] if e else "MISSING", "G": e["G"] if e else []}
    if "C" in f and "F" in f:
        d.update(C=f["C"], F=f["F"], FI=f["FI"])
        source[(b, c)] = "Rate card file"
    elif e and e["C"]:
        std_ff = combine(e["F"], e["I"], lambda net, inc: round(net + inc * GST, 4))  # standard = net + incentive
        d.update(C=e["C"], F=std_ff, FI=e["I"])
        source[(b, c)] = "Portal (not in rate card file)"
    else:
        d.update(C=[], F=[], FI=[])
        source[(b, c)] = "No data"
    d["CI"] = e["J"] if e else []
    data[(b, c)] = d
    roy, mkt = old_extra.get((b, c), (None, None))
    if not is_mfb(b):
        roy = 0  # seller-owned brand: no royalty
    elif not roy:
        roy = cfg.get("default_royalty")
    if "mkt_pct" in f:
        mkt = f["mkt_pct"]
    elif mkt is None:
        mkt = cfg.get("default_marketing")
    d["royalty"], d["marketing"] = roy, mkt

# ---------------------------------------------------------------- slabs (Sell Price excl GT) shared by all keys
m = re.match(r".*!\$([A-Z]+)\$\d+:\$([A-Z]+)\$\d+", wb.defined_names["Commission_Rates"].attr_text)
rate_cols = (openpyxl.utils.column_index_from_string(m.group(2)) - openpyxl.utils.column_index_from_string(m.group(1)) + 1
             if m else 30)
max_slots = rate_cols - 2  # Royalty + Marketing share the same columns
starts = sorted({x for d in data.values() for k in ("C", "F", "FI", "CI") for x, _ in d[k] if x > 0})
merged = []
for x in starts:  # portal fixed-fee edges are inclusive (251 vs 250) - keep the round rate-card limit
    if merged and x - merged[-1] <= 1:
        continue
    merged.append(x)
starts = merged
if len(starts) + 1 > max_slots:
    raise SystemExit(f"{len(starts) + 1} slabs needed, calculator has room for {max_slots}")
slot_hdr = [str(int(x)) for x in starts] + [f"{int(starts[-1])}+"]
# column T covers [previous T, T); last column is read 1 above its edge because portal fixed-fee
# edges are inclusive (e.g. 2001) and were folded onto the round limit above
rep = [x - 1 for x in starts] + [starts[-1] + 1]

# ---------------------------------------------------------------- helpers
thin = Side(style="thin", color=theme.tint(0.6))
BOX = Border(left=thin, right=thin, top=thin, bottom=thin)


def style_header(cell):
    cell.fill, cell.font = theme.header_fill, theme.header_font
    cell.alignment = Alignment(horizontal="center", vertical="center", wrap_text=True)


def add_table(ws, name, ref, headers, key_formula=True):
    if name in ws.tables:
        del ws.tables[name]
    t = Table(displayName=name, ref=ref)
    t.tableStyleInfo = TableStyleInfo(name=theme.table_style, showRowStripes=True)
    t._initialise_columns()
    for col, h in zip(t.tableColumns, headers):
        col.name = h
    if key_formula:
        t.tableColumns[3].calculatedColumnFormula = TableFormula(
            attr_text=f'{name}[[#This Row],[Brand]]&"-"&{name}[[#This Row],[Article Type]]&"-"&{name}[[#This Row],[Gender]]')
    ws.add_table(t)


def set_name(name, ref):
    if name in wb.defined_names:
        del wb.defined_names[name]
    wb.defined_names[name] = DefinedName(name, attr_text=ref)


def clear(ws, from_row=1):
    for tname in list(ws.tables.keys()):
        del ws.tables[tname]
    if ws.max_row >= from_row:
        ws.delete_rows(from_row, ws.max_row - from_row + 1)


def flag(ws, row, cols, note=None):
    for c in cols:
        ws.cell(row, c).fill = theme.flag_fill
    if note:
        ws.cell(row, cols[1] if len(cols) > 1 else cols[0]).comment = Comment(note, "update_calculator")


def note_for(b, c):
    st = data[(b, c)]["status"]
    if st == "PROXY":
        return "Style invalid on portal: values via proxy (same brand code + same category of another brand). Verify."
    if st in ("ERROR", "MISSING"):
        return "No portal data for this Brand-Category - fix the style id in the styles file and rescan."
    return None


# ---------------------------------------------------------------- Parameter1 : Commission + Fixed_Fee (standard)
clear(p1)
n = len(keys)
com_hdr = ["Brand", "Article Type", "Gender", "Vlookup", "Level"] + slot_hdr + ["Royalty", "Marketing"]
ff_hdr = ["Brand", "Article Type", "Gender", "Vlookup", "Level"] + slot_hdr
com_top, com_first, com_last = 1, 2, 1 + n
ff_top = com_last + 2
ff_first, ff_last = ff_top + 1, ff_top + n
for top, hdr in ((com_top, com_hdr), (ff_top, ff_hdr)):
    for i, h in enumerate(hdr, 1):
        style_header(p1.cell(top, i, h))
for idx, (b, c, g) in enumerate(keys):
    d = data[(b, c)]
    for tname, first, kind in (("Commission", com_first, "C"), ("Fixed_Fee", ff_first, "F")):
        r = first + idx
        p1.cell(r, 1, b); p1.cell(r, 2, c); p1.cell(r, 3, g)
        p1.cell(r, 4, f'={tname}[[#This Row],[Brand]]&"-"&{tname}[[#This Row],[Article Type]]&"-"&{tname}[[#This Row],[Gender]]')
        p1.cell(r, 5, fees.label_for(d["level"]))
        for j, x in enumerate(rep):
            v = value_at(d[kind], x)
            if v is not None:
                v = round(v / GST / 100, 4) if kind == "C" else round(v / GST, 2)
            cell = p1.cell(r, 6 + j, v)
            if kind == "C":
                cell.number_format = "0.0%"
        if kind == "C":
            p1.cell(r, 6 + len(slot_hdr), d["royalty"]).number_format = "0%"
            p1.cell(r, 7 + len(slot_hdr), d["marketing"]).number_format = "0%"
        if note_for(b, c):
            flag(p1, r, [1, 2, 3, 4, 5], note_for(b, c))
add_table(p1, "Commission", f"A{com_top}:{get_column_letter(len(com_hdr))}{com_last}", com_hdr)
add_table(p1, "Fixed_Fee", f"A{ff_top}:{get_column_letter(len(ff_hdr))}{ff_last}", ff_hdr)
last_rate = get_column_letter(5 + rate_cols)
set_name("Commission_Keys", f"Parameter1!$D${com_first}:$D${com_last}")
set_name("Commission_Levels", f"Parameter1!$E${com_first}:$E${com_last}")
set_name("Commission_Rates", f"Parameter1!$F${com_first}:${last_rate}${com_last}")
set_name("Fixed_Fee_Keys", f"Parameter1!$D${ff_first}:$D${ff_last}")
set_name("Fixed_Fee_Rates", f"Parameter1!$F${ff_first}:${last_rate}${ff_last}")

# every formula that reads the commission header row (slot names, Royalty/Marketing lookup) -> new header row
HDR_REF = re.compile(r"Parameter1!\$F\$\d+:\$([A-Z]+)\$\d+")
for ws in (tp, sp, cc):
    for row in ws.iter_rows():
        for cell in row:
            if isinstance(cell.value, str) and "Parameter1!" in cell.value:
                cell.value = HDR_REF.sub(lambda mm: f"Parameter1!$F${com_top}:${mm.group(1)}${com_top}", cell.value)
    for t in ws.tables.values():
        for tc in t.tableColumns:
            f = tc.calculatedColumnFormula
            if f is not None and "Parameter1!" in (f.attr_text or ""):
                tc.calculatedColumnFormula = TableFormula(attr_text=HDR_REF.sub(
                    lambda mm: f"Parameter1!$F${com_top}:${mm.group(1)}${com_top}", f.attr_text))

# ---------------------------------------------------------------- Parameter : TDS_TCS, Return Fee, GT Charges
tds_label, tds_value = par["A1"].value, par["B1"].value
old_rf = re.match(r"(\w+)\[", wb.defined_names["Return_Fee"].attr_text) if "Return_Fee" in wb.defined_names else None
rf_name = old_rf.group(1) if old_rf else "Return_Fee_Table"
if "GT" in wb.defined_names:
    del wb.defined_names["GT"]
# eDots: a Brand x Category the portal gave no answer for keeps the calculator's last GT, never 0
if "GT_Charges" in par.tables:
    old_hdr, old_rows = _table(par, "GT_Charges")
    old_starts = [0.0] + [float(str(h).rstrip("+")) for h in old_hdr[5:]][:-1]
    for row in old_rows:
        d = data.get((row[0], row[1]))
        if d is not None and not d["G"] and all(isinstance(v, (int, float)) for v in row[5:]) and any(row[5:]):
            d["G"] = list(zip(old_starts, row[5:]))
            d["level"] = d["level"] or row[4]
clear(par)
par["A1"], par["B1"] = tds_label or "TDS_TCS", tds_value if tds_value is not None else cfg.get("tds_tcs")
set_name("TDS_TCS", "Parameter!$B$1")
par["A3"] = "Return Fee"
par["A3"].font = theme.accent_font
for i, h in enumerate(["Level", "L", "Z", "N"], 1):
    style_header(par.cell(4, i, h))
rf_rows = fees.table()
for r, row in enumerate(rf_rows, 5):
    for i, v in enumerate(row, 1):
        par.cell(r, i, v)
rf_last = 4 + len(rf_rows)
add_table(par, rf_name, f"A4:D{rf_last}", ["Level", "L", "Z", "N"], key_formula=False)
set_name("Return_Fee", f"{rf_name}[]")

gt_starts = sorted({x for d in data.values() for x, _ in d["G"] if x > 0})
band_hdr = [str(int(x)) for x in gt_starts] + [f"{int(gt_starts[-1])}+"]
gt_title, gt_top = rf_last + 2, rf_last + 3
gt_first = gt_top + 1
par.cell(gt_title, 1, "GT Charges").font = theme.accent_font
gt_hdr = ["Brand", "Category", "Gender", "Key", "Portal Level"] + band_hdr
for i, h in enumerate(gt_hdr, 1):
    style_header(par.cell(gt_top, i, h))
gt_rep = [x - 1 for x in gt_starts] + [gt_starts[-1]]
for idx, (b, c, g) in enumerate(keys):
    r = gt_first + idx
    d = data[(b, c)]
    par.cell(r, 1, b); par.cell(r, 2, c); par.cell(r, 3, g)
    par.cell(r, 4, f"{b}-{c}-{g}")
    par.cell(r, 5, int(d["level"]) if d["level"] else None)
    for i, x in enumerate(gt_rep):
        par.cell(r, 6 + i, value_at(d["G"], x))
    if note_for(b, c):
        flag(par, r, [1, 2, 3, 4, 5])
gt_last = gt_first + n - 1
gt_last_col = get_column_letter(len(gt_hdr))
add_table(par, "GT_Charges", f"A{gt_top}:{gt_last_col}{gt_last}", gt_hdr, key_formula=False)
for col, w in zip("ABCDE", (14, 13, 9, 30, 11)):
    par.column_dimensions[col].width = w
set_name("GT_Keys", f"Parameter!$D${gt_first}:$D${gt_last}")
set_name("GT_Rates", f"Parameter!$F${gt_first}:${gt_last_col}${gt_last}")

# GT thresholds live in the hidden _Calc_Config sheet, read from the GT_Charges header
cc_row_band, cc_row_thr = 5, 6  # rows 1-3 = slab config of the template
cc.cell(cc_row_band, 1, "GT Band")
cc.cell(cc_row_thr, 1, "GT Threshold")
for i in range(len(band_hdr)):
    col = get_column_letter(2 + i)
    cc.cell(cc_row_band, 2 + i, f"=INDEX(Parameter!$F${gt_top}:${gt_last_col}${gt_top},1,{i + 1})")
    cc.cell(cc_row_thr, 2 + i, f'=IF(ISNUMBER(SEARCH("+",{col}{cc_row_band}&"")),1E+99,--{col}{cc_row_band})')
for i in range(len(band_hdr), 40):  # clear leftovers of a previous run
    cc.cell(cc_row_band, 2 + i).value = None
    cc.cell(cc_row_thr, 2 + i).value = None
thr_last = get_column_letter(1 + len(band_hdr))
set_name("GT_Thresholds", f"_Calc_Config!$B${cc_row_thr}:${thr_last}${cc_row_thr}")

# ---------------------------------------------------------------- Parameter Incentive
if "Parameter Incentive" in wb.sheetnames:
    old = wb["Parameter Incentive"]
    mode_val, date_val = old["B1"].value, old["B2"].value
    del wb["Parameter Incentive"]
else:
    mode_val, date_val = cfg.get("rate_card_mode", "Incentivised"), "=TODAY()"
pi = wb.create_sheet("Parameter Incentive", wb.sheetnames.index("Parameter1") + 1)
pi["A1"], pi["B1"] = "Rate Card Mode", mode_val
pi["A2"], pi["B2"] = "Pricing Date", date_val
pi["B2"].number_format = "dd-mmm-yyyy"
pi["A1"].font = pi["A2"].font = Font(bold=True)
pi["B1"].font = theme.accent_font
dv = DataValidation(type="list", formula1='"Incentivised,Standard"', allow_blank=False)
pi.add_data_validation(dv)
dv.add("B1")
inc_hdr = ["Brand", "Article Type", "Gender", "Vlookup", "Term Start", "Term End"] + slot_hdr
ic_top, ic_first, ic_last = 4, 5, 4 + n
if_top = ic_last + 2
if_first, if_last = if_top + 1, if_top + n
for top, _ in ((ic_top, 0), (if_top, 0)):
    for i, h in enumerate(inc_hdr, 1):
        style_header(pi.cell(top, i, h))
for idx, (b, c, g) in enumerate(keys):
    d, f = data[(b, c)], rc.get((b, c), {})
    for first, tname, term_key, kind in ((ic_first, "Incentive_Commission", "com", "CI"),
                                          (if_first, "Incentive_Fixed_Fee", "ff", "FI")):
        r = first + idx
        pi.cell(r, 1, b); pi.cell(r, 2, c); pi.cell(r, 3, g)
        pi.cell(r, 4, f'={tname}[[#This Row],[Brand]]&"-"&{tname}[[#This Row],[Article Type]]&"-"&{tname}[[#This Row],[Gender]]')
        s, e = f.get(term_key, (None, None))
        for j, v in ((5, s), (6, e)):
            pi.cell(r, j, to_date(v)).number_format = "dd-mmm-yyyy"
        for j, x in enumerate(rep):
            v = value_at(d[kind], x, 0) or 0
            if kind == "CI":
                pi.cell(r, 7 + j, round(v / GST / 100, 4)).number_format = "0.0%"
            else:
                pi.cell(r, 7 + j, v)
        if source[(b, c)] != "Rate card file":
            flag(pi, r, [1, 2, 3, 4, 5, 6])
add_table(pi, "Incentive_Commission", f"A{ic_top}:{get_column_letter(len(inc_hdr))}{ic_last}", inc_hdr)
add_table(pi, "Incentive_Fixed_Fee", f"A{if_top}:{get_column_letter(len(inc_hdr))}{if_last}", inc_hdr)
pi.freeze_panes = f"G{ic_first}"
for i, w in enumerate([13, 14, 8, 26, 12, 12], 1):
    pi.column_dimensions[get_column_letter(i)].width = w
inc_first_col, inc_last_col = get_column_letter(7), get_column_letter(6 + rate_cols)
S = "'Parameter Incentive'"
for nm, ref in {
    "RateCard_Mode": f"{S}!$B$1", "Pricing_Date": f"{S}!$B$2",
    "Inc_Comm_Keys": f"{S}!$D${ic_first}:$D${ic_last}", "Inc_Comm_Start": f"{S}!$E${ic_first}:$E${ic_last}",
    "Inc_Comm_End": f"{S}!$F${ic_first}:$F${ic_last}",
    "Inc_Comm_Rates": f"{S}!${inc_first_col}${ic_first}:${inc_last_col}${ic_last}",
    "Inc_FF_Keys": f"{S}!$D${if_first}:$D${if_last}", "Inc_FF_Start": f"{S}!$E${if_first}:$E${if_last}",
    "Inc_FF_End": f"{S}!$F${if_first}:$F${if_last}",
    "Inc_FF_Rates": f"{S}!${inc_first_col}${if_first}:${inc_last_col}${if_last}",
}.items():
    set_name(nm, ref)

# Net rates = standard - incentive while the incentive term / Rate Card Mode applies (per Brand-Category).
# The calculator uses these when the style is within its Anchor Max LP, the standard rates otherwise.
nc_top = if_last + 2
nc_first, nc_last = nc_top + 1, nc_top + n
nf_top = nc_last + 2
nf_first, nf_last = nf_top + 1, nf_top + n
net_hdr = ["Brand", "Article Type", "Gender", "Vlookup", "Incentive"] + slot_hdr
for top in (nc_top, nf_top):
    for i, h in enumerate(net_hdr, 1):
        style_header(pi.cell(top, i, h))
for idx, (b, c, g) in enumerate(keys):
    for first, tname, inc_row, std_row, pct in ((nc_first, "Net_Commission", ic_first + idx, com_first + idx, True),
                                                 (nf_first, "Net_Fixed_Fee", if_first + idx, ff_first + idx, False)):
        r = first + idx
        pi.cell(r, 1, b); pi.cell(r, 2, c); pi.cell(r, 3, g)
        pi.cell(r, 4, f'={tname}[[#This Row],[Brand]]&"-"&{tname}[[#This Row],[Article Type]]&"-"&{tname}[[#This Row],[Gender]]')
        pi.cell(r, 5, f'=IF(AND(RateCard_Mode="Incentivised",OR($E${inc_row}="",$E${inc_row}<=Pricing_Date),'
                      f'OR($F${inc_row}="",$F${inc_row}>=Pricing_Date)),"Applied","Not Applied")')
        for j in range(len(slot_hdr)):
            std = f"Parameter1!{get_column_letter(6 + j)}{std_row}"
            inc = f"{get_column_letter(7 + j)}{inc_row}"
            cell = pi.cell(r, 6 + j, f'=IFERROR({std}-IF($E{r}="Applied",{inc},0),0)')
            if pct:
                cell.number_format = "0.0%"
add_table(pi, "Net_Commission", f"A{nc_top}:{get_column_letter(len(net_hdr))}{nc_last}", net_hdr)
add_table(pi, "Net_Fixed_Fee", f"A{nf_top}:{get_column_letter(len(net_hdr))}{nf_last}", net_hdr)
for top, label in ((nc_top, "Net Commission % (standard - incentive when Applied)"),
                   (nf_top, "Net Fixed Fee Rs excl GST (standard - incentive when Applied)")):
    pi.cell(top - 1, 7, label).font = theme.accent_font
net_last_col = get_column_letter(5 + len(slot_hdr))
set_name("Net_Comm_Rates", f"{S}!$F${nc_first}:${net_last_col}${nc_last}")
set_name("Net_FF_Rates", f"{S}!$F${nf_first}:${net_last_col}${nf_last}")

# ---------------------------------------------------------------- Style Anchor (per-style incentive limit)
# A style with an INCENTIVE recommendation only gets the incentivised rate card while its List Price is
# <= Anchor Price x (1 + Tolerance%), Anchor Price = List Price at which the settlement WITH incentive equals
# the recommended settlement. Above that the standard rate card applies (verified on the portal 04-Oct-2026).
if "Style Anchor" in wb.sheetnames:
    del wb["Style Anchor"]
model = CalcModel(wb, GST)
style_key = {}
for ws in (tp, sp):
    h = {str(c.value).strip().lower(): c.column for c in ws[1] if c.value is not None}
    for r in range(2, ws.max_row + 1):
        sid = ws.cell(r, h["style id"]).value
        if sid not in (None, ""):
            try:
                style_key[int(float(sid))] = (ws.cell(r, h["brand"]).value, ws.cell(r, h["category"]).value)
            except ValueError:
                pass
sa = wb.create_sheet("Style Anchor", wb.sheetnames.index("Parameter Incentive") + 1)
sa["A1"], sa["B1"] = "Anchors fetched", anchor_meta.get("fetched", "")[:10] or "no anchors file"
sa["A1"].font = Font(bold=True)
sa["B1"].font = theme.accent_font
sa["D1"] = ("Incentive applies only while List Price <= Max List Price = Anchor Price x (1 + Tolerance %). "
            "Anchor Price = List Price where the settlement with incentive equals the Anchor Settlement.")
sa["D2"] = ("TP rate card (the style's own TP Comm % / TP Fixed Fee, incl GST) applies while the gross settlement "
            "<= the style's highest TP Settlement valid on the Pricing Date (table on the right). "
            "Refresh every event (anchors-only scan) and run the update again.")
for _old in ("TP_Commission", "TP_Fixed_Fee"):
    if _old in wb.defined_names:
        del wb.defined_names[_old]
sa_hdr = ["Style id", "Brand", "Category", "Anchor Settlement", "Tolerance %", "Anchor Price", "Max List Price",
          "Max Sell Price", "Opt-in", "Updated"]
for i, h in enumerate(sa_hdr, 1):
    style_header(sa.cell(4, i, h))
anchor_rows, not_in_calc = [], 0
for a in anchors:
    key = style_key.get(a["style"])
    if not key or key not in model:
        not_in_calc += 1  # style not in the calculator: nothing to price
        continue
    ap = model.anchor_price(key, a["settlement"], extra=extra_of(charges.get(a["style"], {})))
    max_lp = round(ap * (1 + a["tolerance"] / 100), 2) if ap else None
    max_lp = limits.pop(a["style"], max_lp)  # eDots: the portal's own limit, where it was measured
    max_sell = round(max_lp - model.parts(key, max_lp)[0], 2) if max_lp else None
    anchor_rows.append([a["style"], key[0], key[1], a["settlement"], a["tolerance"], ap, max_lp, max_sell,
                        "Yes" if a["optin"] else "No", a["updated"]])
for sid_, max_lp in sorted(limits.items()):  # eDots: a limit Myntra applies without a recommendation
    key = style_key.get(sid_)
    if max_lp < 9999 and key and key in model:
        anchor_rows.append([sid_, key[0], key[1], None, None, None, max_lp,
                            round(max_lp - model.parts(key, max_lp)[0], 2), "", None])
for r, vals in enumerate(anchor_rows or [[None] * len(sa_hdr)], 5):
    for i, v in enumerate(vals, 1):
        sa.cell(r, i, v)
sa_last = 4 + max(len(anchor_rows), 1)
add_table(sa, "Style_Anchor", f"A4:{get_column_letter(len(sa_hdr))}{sa_last}", sa_hdr, key_formula=False)
sa.freeze_panes = "A5"
for i, w in enumerate((12, 16, 14, 12, 11, 12, 12, 12, 8, 12), 1):
    sa.column_dimensions[get_column_letter(i)].width = w
set_name("Anchor_Styles", f"'Style Anchor'!$A$5:$A${sa_last}")
set_name("Anchor_Max_LP", f"'Style Anchor'!$G$5:$G${sa_last}")
set_name("Anchor_Max_Sell", f"'Style Anchor'!$H$5:$H${sa_last}")
set_name("Anchor_Optin", f"'Style Anchor'!$I$5:$I${sa_last}")
tp_hdr = ["Style id", "Brand", "TP Settlement", "From", "To", "Cohort", "Opt-in", "TP Comm %", "TP Fixed Fee"]
tp_rows = [t for t in tp_recs if t["style"] in style_key and t["end"].date() >= cfg["_today"]]
tp_rows.sort(key=lambda t: (t["style"], t["start"]))
TPC = 12  # column L
for i, h in enumerate(tp_hdr):
    style_header(sa.cell(4, TPC + i, h))
for r, t in enumerate(tp_rows or [None], 5):
    if t:
        vals = [t["style"], style_key[t["style"]][0], t["settlement"], t["start"], t["end"], t["cohort"],
                "Yes" if t["optin"] else "No", t["commission"], t["fixed_fee"]]
        for i, v in enumerate(vals):
            cell = sa.cell(r, TPC + i, v)
            if i in (3, 4):
                cell.number_format = "dd-mmm-yyyy"
            elif i == 7:
                cell.number_format = "0.00%"
tp_last = 4 + max(len(tp_rows), 1)
L1, L2 = get_column_letter(TPC), get_column_letter(TPC + len(tp_hdr) - 1)
add_table(sa, "TP_Windows", f"{L1}4:{L2}{tp_last}", tp_hdr, key_formula=False)
for i, w in enumerate((12, 14, 13, 12, 12, 22, 8, 11, 12)):
    sa.column_dimensions[get_column_letter(TPC + i)].width = w
for nm, off in (("TP_Styles", 0), ("TP_Settle", 2), ("TP_From", 3), ("TP_To", 4), ("TP_Optin", 6),
                ("TP_Comm", 7), ("TP_FF", 8)):
    col = get_column_letter(TPC + off)
    set_name(nm, f"'Style Anchor'!${col}$5:${col}${tp_last}")
if "Anchor_Limit" in wb.defined_names:
    del wb.defined_names["Anchor_Limit"]

# ---------------------------------------------------------------- Style Charges (eDots, 22 Dec 2026, owner's yes)
# What Myntra takes off a style's settlement beyond commission and fixed fee (the first: Collection Cost, a share of the
# Sell Price). One column per charge found on the portal: a new one comes by itself, here and in the calculator sheets.
# Looked up by Style id, so rows pasted into TP TO SP / SP TO TP get theirs; a style that was not read says NOT READ.
for old_sheet in ("Collection Cost", "Style Charges"):
    if old_sheet in wb.sheetnames:
        del wb[old_sheet]
co = wb.create_sheet("Style Charges", wb.sheetnames.index("Style Anchor") + 1)
co["A1"] = ("Charges Myntra takes off each style's settlement beyond commission and fixed fee, incl GST, read from the portal's "
            "settlement calculator. % is of the Sell Price. A new Myntra charge gets its own column by itself.")
co["A2"] = "A style missing here shows NOT READ and is priced without these charges: check it on the portal."
co_hdr = ["Style id", "Total %", "Total Rs"]
for n_ in charge_names:
    co_hdr += [f"{n_} %"] + ([f"{n_} Rs"] if n_ in charge_fixed else [])
for i, h in enumerate(co_hdr, 1):
    style_header(co.cell(4, i, h))
    co.column_dimensions[get_column_letter(i)].width = 16
for r, (sid_, parts_) in enumerate(sorted(charges.items()) or [(None, {})], 5):
    total = extra_of(parts_)
    vals = [sid_, round(total[0], 5), round(total[1], 2)]
    for n_ in charge_names:
        share_, fixed_ = parts_.get(n_, (0, 0))
        vals += [share_] + ([fixed_] if n_ in charge_fixed else [])
    for i, v in enumerate(vals, 1):
        co.cell(r, i, v).number_format = "0" if i == 1 else "0.00%" if co_hdr[i - 1].endswith("%") else "0.00"
co_last = 4 + max(len(charges), 1)
add_table(co, "Style_Charges", f"A4:{get_column_letter(len(co_hdr))}{co_last}", co_hdr, key_formula=False)
co.freeze_panes = "B5"
set_name("Charge_Styles", f"'Style Charges'!$A$5:$A${co_last}")
set_name("Charge_Table", f"'Style Charges'!$A$5:${get_column_letter(len(co_hdr))}${co_last}")


# ---------------------------------------------------------------- calculator formulas
def header(ws):
    return {c.value: c.column for c in ws[1] if c.value is not None}


def set_col(ws, table, col_name, formula, row_formula=None):
    """formula: table formula (structured refs, same for every row). row_formula(r): A1 formula for row r."""
    hdr = [c.value for c in ws[1]]
    if col_name not in hdr:
        return
    ci = hdr.index(col_name) + 1
    for r in range(2, ws.max_row + 1):
        if ws.cell(r, 1).value is not None:
            ws.cell(r, ci, "=" + (row_formula(r) if row_formula else formula))
    for tc in table.tableColumns:
        if tc.name == col_name:
            tc.calculatedColumnFormula = TableFormula(attr_text=row_formula(2) if row_formula else formula)


def ensure_cols(ws, table, names):
    """(Re)build the helper columns at the right end of the calculator table: any helper column of this or an
    earlier version is removed first, then `names` are appended and grouped (outline -/+ button)."""
    first, last = table.ref.split(":")
    c1, r1 = openpyxl.utils.cell.coordinate_from_string(first)
    c2, r2 = openpyxl.utils.cell.coordinate_from_string(last)
    end = openpyxl.utils.column_index_from_string(c2)
    while table.tableColumns and (table.tableColumns[-1].name in ALL_HELPERS
                                  or table.tableColumns[-1].name.startswith(CHARGE)):
        for r in range(r1, ws.max_row + 1):
            ws.cell(r, end).value = None
        ws.column_dimensions[get_column_letter(end)].outline_level = 0
        table.tableColumns.pop()
        end -= 1
    start = end + 1
    next_id = max(tc.id for tc in table.tableColumns) + 1
    for name in names:
        end += 1
        if any(ws.cell(r, end).value not in (None, "") for r in range(r1, r2 + 1)):
            raise SystemExit(f"{ws.title}: column {get_column_letter(end)} right of the table is not empty")
        for r in range(r1, r2 + 1):
            src, dst = ws.cell(r, start - 1), ws.cell(r, end)
            if src.has_style:
                dst._style = copy(src._style)
        ws.cell(r1, end, name)
        table.tableColumns.append(TableColumn(id=next_id, name=name))
        next_id += 1
    table.ref = f"{c1}{r1}:{get_column_letter(end)}{r2}"
    if table.autoFilter is not None:
        table.autoFilter.ref = table.ref
    for col in range(start, end + 1):
        dim = ws.column_dimensions[get_column_letter(col)]
        dim.width, dim.outline_level, dim.hidden = 14, 1, False
    ws.sheet_format.outlineLevelCol = max(ws.sheet_format.outlineLevelCol or 0, 1)


def gt_by_price(key, price):
    return (f"IFERROR(INDEX(GT_Rates,MATCH({key},GT_Keys,0),"
            f"MATCH(1,INDEX(({price}<GT_Thresholds)*1,0),0)),0)")


def list_price_from_sp(key, spv):
    row = f"INDEX(GT_Rates,MATCH({key},GT_Keys,0),0)"
    return f"IFERROR({spv}+INDEX({row},1,MATCH(1,INDEX((({spv}+{row})<GT_Thresholds)*1,0),0)),0)"


GST_TXT = repr(GST).rstrip("0").rstrip(".")
ALL_HELPERS = {"Rate Row", "Inc FF On", "Inc Comm On", "Anchor Limit", "Anchor Max LP", "Anchor Max Sell",
               "Incentive Status", "Incentive Opt-in", "TP Opt-in", "TP Limit", "TP Sell", "TP Comm %",
               "TP Fixed Fee", "Extra Charges %", "Extra Charges Rs", "Collection %", "Collection Cost"}
CHARGE = "Myntra "  # a column of one charge per style: "Myntra Collection Cost"; rebuilt on every update


def less_charges(ws, table, tname):
    """The charges per style in the formulas V2 keeps from the template: S01-S30 (the share off the divisor beside TDS_TCS,
    the rupees on top beside Return Charges), Payout and Desired Gross Settlement Amount. A formula that has them stays."""
    R_ = lambda c: f"{tname}[[#This Row],[{c}]]"  # noqa: E731
    share, fixed = f"-N({R_('Extra Charges %')})", f"+N({R_('Extra Charges Rs')})/(1-{R_('Return %')})"
    cost = f"-{R_('Sell Price')}*N({R_('Extra Charges %')})-N({R_('Extra Charges Rs')})"

    def fix(col, text):
        if col in ("Payout", "Desired Gross Settlement Amount"):
            tail = cost + (f"-N({R_('Extra Charges Rs')})*{R_('Return %')}/(1-{R_('Return %')})" if col == "Payout" else "")
            return text if text.endswith(tail) else text + tail
        ret = R_("Return Charges")
        text = text.replace("-TDS_TCS" + share, "-TDS_TCS").replace("-TDS_TCS", "-TDS_TCS" + share)
        return text.replace(ret + fixed, ret).replace(ret, ret + fixed)
    cols = {c.value: c.column for c in ws[1] if c.value in ("Payout", "Desired Gross Settlement Amount")
            or re.fullmatch(r"S\d\d", str(c.value))}
    for col, ci in cols.items():
        for r in range(2, ws.max_row + 1):
            v = ws.cell(r, ci).value
            if isinstance(v, str) and v.startswith("="):
                ws.cell(r, ci).value = fix(col, v)
    for tc in table.tableColumns:
        if tc.name in cols and tc.calculatedColumnFormula is not None and tc.calculatedColumnFormula.attr_text:
            tc.calculatedColumnFormula.attr_text = fix(tc.name, tc.calculatedColumnFormula.attr_text)


for tname, ws, table in ((TP, tp, tp_table), (SPT, sp, sp_table)):
    helpers = ([CHARGE + n for n in charge_names] + ["Extra Charges %", "Extra Charges Rs", "Incentive Status", "Incentive Opt-in", "TP Opt-in", "TP Limit", "TP Comm %", "TP Fixed Fee",
                "Anchor Max LP"]
               + (["Anchor Max Sell", "TP Sell"] if ws is tp else []))
    ensure_cols(ws, table, helpers)
    R = lambda c: f"{tname}[[#This Row],[{c}]]"  # noqa: E731
    style_col = next((h for h in header(ws) if str(h).strip().lower() == "style id"), None)
    if style_col is None:
        raise SystemExit(f"{ws.title}: 'Style id' column missing")
    sid = f"MATCH(--{R(style_col)},Anchor_Styles,0)"
    for col, nm in (("Anchor Max LP", "Anchor_Max_LP"), ("Anchor Max Sell", "Anchor_Max_Sell")):
        set_col(ws, table, col, f'IFERROR(IF(INDEX({nm},{sid})="","",INDEX({nm},{sid})),"")')
    look = lambda i: f'INDEX(Charge_Table,MATCH(--{R(style_col)},Charge_Styles,0),{i})'  # noqa: E731, B023
    set_col(ws, table, "Extra Charges %", f'IFERROR({look(2)},"NOT READ")')
    set_col(ws, table, "Extra Charges Rs", f'IFERROR({look(3)},"NOT READ")')
    for cn in charge_names:  # rupees of each charge at this row's Sell Price
        rupees = f'+{look(co_hdr.index(f"{cn} Rs") + 1)}' if cn in charge_fixed else ""
        set_col(ws, table, CHARGE + cn, f'IFERROR({R("Sell Price")}*{look(co_hdr.index(f"{cn} %") + 1)}{rupees},"NOT READ")')
    less_charges(ws, table, tname)
    # latest-starting TP event valid on the Pricing Date wins; within it the highest TP settlement
    # (MAXIFS, not array formulas: Excel 365 adds implicit intersection to array formulas written by openpyxl)
    sid_v = f"--{R(style_col)}"
    latest = (f'_xlfn.MAXIFS(TP_From,TP_Styles,{sid_v},TP_From,"<="&Pricing_Date,'
              f'TP_To,">="&Pricing_Date)')
    in_event = f'TP_Styles,{sid_v},TP_From,{latest},TP_To,">="&Pricing_Date'
    set_col(ws, table, "TP Limit", f'IFERROR(IF(_xlfn.MAXIFS(TP_Settle,{in_event})=0,"",_xlfn.MAXIFS(TP_Settle,{in_event})),"")')
    for col, nm in (("TP Comm %", "TP_Comm"), ("TP Fixed Fee", "TP_FF")):
        set_col(ws, table, col, f'IF(N({R("TP Limit")})=0,"",IFERROR(_xlfn.MAXIFS({nm},{in_event},'
                                f'TP_Settle,{R("TP Limit")}),""))')
    # portal opt-in status: incentive recommendation (Style Anchor) and the TP event valid on the Pricing Date;
    # blank when the style has no incentive recommendation / no TP event
    set_col(ws, table, "Incentive Opt-in", f'IFERROR(INDEX(Anchor_Optin,{sid})&"","")')
    set_col(ws, table, "TP Opt-in", f'IF(N({R("TP Limit")})=0,"",IF(COUNTIFS(TP_Optin,"Yes",{in_event})>0,"Yes","No"))')
    set_col(ws, table, "GT Charges", gt_by_price(R("Brand-Category"), R("List Price")))
    # row-level Comm % / Fixed Fee: net (incentive) rates only while List Price <= the style's Anchor Max LP
    m, sl = f"MATCH({R('Brand-Category')},Commission_Keys,0)", R("Slab Slot")
    ok = f'IFERROR(OR({R("Anchor Max LP")}="",{R("List Price")}<={R("Anchor Max LP")}),TRUE)'
    nc, cs = f"INDEX(Net_Comm_Rates,{m},{sl})", f"INDEX(Commission_Rates,{m},{sl})"
    nf, fs = f"INDEX(Net_FF_Rates,{m},{sl})", f"INDEX(Fixed_Fee_Rates,{m},{sl})"
    # TP rate card first: while the settlement with the TP rates <= the style's TP Limit
    tp_c, tp_f = f"N({R('TP Comm %')})", f"N({R('TP Fixed Fee')})"  # incl GST
    tp_ok = f'IFERROR(AND(N({R("TP Limit")})>0,{R("Sell Price")}*(1-{tp_c}-N({R("Extra Charges %")}))-{tp_f}-N({R("Extra Charges Rs")})<={R("TP Limit")}),FALSE)'
    set_col(ws, table, "Comm %", f"IFERROR(IF({tp_ok},{tp_c}/{GST_TXT},IF({ok},{nc},{cs})),0)")
    set_col(ws, table, "Fixed Fee", f"IFERROR(IF({tp_ok},{tp_f}/{GST_TXT},IF({ok},{nf},{fs})),0)")
    set_col(ws, table, "Incentive Status", f'IF(N({R("List Price")})=0,"",IF({tp_ok},"TP Applied",'
                                            f'IFERROR(IF(AND({ok},OR({nf}<{fs},{nc}<{cs})),"Incentive Applied",'
                                            f'"Not Applied"),"Not Applied")))')
set_col(tp, tp_table, "List Price", list_price_from_sp(f"{TP}[[#This Row],[Brand-Category]]", f"{TP}[[#This Row],[SP]]"))

# TP TO SP slab columns: Sell Price for the TP with the net (incentive) rates; if it is above the style's
# Anchor Max Sell (= Anchor Max LP - GT) the slab uses the standard rates (S01-S30 then solve with them)
hp = header(tp)
for need in ("TP", "Return %", "Return Charges", "Marketing.", "Royalty", "Brand-Category", "Anchor Max Sell", "Extra Charges %", "Extra Charges Rs"):
    if need not in hp:
        raise SystemExit(f"TP TO SP: column '{need}' missing")
L = {k: get_column_letter(v) for k, v in hp.items()}


def slot_formulas(r, j):
    a = lambda c: f"${L[c]}{r}"  # noqa: E731
    m = f"MATCH({a('Brand-Category')},Commission_Keys,0)"
    nf, fs = f"INDEX(Net_FF_Rates,{m},{j})", f"INDEX(Fixed_Fee_Rates,{m},{j})"
    nc, cs = f"INDEX(Net_Comm_Rates,{m},{j})", f"INDEX(Commission_Rates,{m},{j})"
    sell_inc = (f"({a('TP')}+({nf}*{GST_TXT}+N({a('Extra Charges Rs')}))/(1-{a('Return %')})+{a('Return Charges')})"
                f"/(1-{nc}*{GST_TXT}-{a('Marketing.')}-{a('Royalty')}-TDS_TCS-N({a('Extra Charges %')}))")
    ms = a("Anchor Max Sell")
    ok = f'IFERROR(OR({ms}="",{sell_inc}<={ms}),TRUE)'
    p = f"{L[f'P{j:02d}']}{r}"
    return (f'IF({p}="","",IFERROR(IF({ok},{nf},{fs})*{GST_TXT},0))',
            f'IF({p}="","",IFERROR(IF({ok},{nc},{cs})*{GST_TXT},0))')


for j in range(1, rate_cols + 1):
    set_col(tp, tp_table, f"F{j:02d}", None, lambda r, j=j: slot_formulas(r, j)[0])
    set_col(tp, tp_table, f"C{j:02d}", None, lambda r, j=j: slot_formulas(r, j)[1])

# TP rate card in TP TO SP: Sell Price for the TP with the TP rates; used as SP while its settlement <= TP Limit
R5 = lambda c: f"{TP}[[#This Row],[{c}]]"  # noqa: E731
TP_K, TP_X = f"N({R5('Extra Charges %')})", f"N({R5('Extra Charges Rs')})"
TP_C, TP_F = f"N({R5('TP Comm %')})", f"N({R5('TP Fixed Fee')})"  # incl GST
sell_tp = (f"({R5('TP')}+({TP_F}+{TP_X})/(1-{R5('Return %')})+{R5('Return Charges')})"
           f"/(1-{TP_C}-{R5('Marketing.')}-{R5('Royalty')}-TDS_TCS-{TP_K})")
set_col(tp, tp_table, "TP Sell", f'IF(N({R5("TP Limit")})=0,"",IFERROR(IF({sell_tp}*(1-{TP_C}-{TP_K})-{TP_F}-{TP_X}<={R5("TP Limit")},'
                                 f'{sell_tp},""),""))')
# number formats of the helper columns
for ws in (tp, sp):
    h = header(ws)
    for r in range(2, ws.max_row + 1):
        if ws.cell(r, 1).value is None:
            continue
        for col, fmt in (("Extra Charges %", "0.00%"), ("Extra Charges Rs", "0.00"),
                         *((CHARGE + n, "0.00") for n in charge_names), ("TP Comm %", "0.00%"), ("TP Fixed Fee", "0.00"), ("TP Limit", "0.00"),
                         ("Anchor Max LP", "0.00"), ("Anchor Max Sell", "0.00"), ("TP Sell", "0.00")):
            if col in h:
                ws.cell(r, h[col]).number_format = fmt
sp_ci = hp.get("SP")
if sp_ci is None:
    raise SystemExit("TP TO SP: column 'SP' missing")
sp_prefix = f'IF(N({R5("TP Sell")})>0,{R5("TP Sell")},'


# eDots, 22 Dec 2026: the first slab whose upper limit the price is under can give a price below that slab (no price pays
# exactly the TP); its rates do not hold there and the payout fell short of the TP. Then the slab's first price.
SLOT = f"MATCH(1,INDEX(({TP}[[#This Row],[S01]:[S30]]<Price_Thresholds)*({TP}[[#This Row],[S01]:[S30]]<>\"\"),0),0)"
PICK = f"INDEX({TP}[[#This Row],[S01]:[S30]],1,{SLOT})"
FLOOR = f"IF({SLOT}=1,0,INDEX(Price_Thresholds,1,MAX(1,{SLOT}-1)))"
PICK_IN_SLAB = f"IF({PICK}<{FLOOR},{FLOOR}+1,{PICK})"


def wrap_sp(text):
    text = text.lstrip("=")
    inner = text[len(sp_prefix):-1] if text.startswith(sp_prefix) else text
    if PICK_IN_SLAB not in inner:
        if inner.count(PICK) != 1:
            raise SystemExit("TP TO SP: the SP formula is not the one known, slab limit not added")
        inner = inner.replace(PICK, PICK_IN_SLAB)
    return sp_prefix + inner + ")"


for r in range(2, tp.max_row + 1):
    if tp.cell(r, 1).value is None:
        continue
    cell = tp.cell(r, sp_ci)
    v = cell.value
    if isinstance(v, ArrayFormula):
        cell.value = ArrayFormula(v.ref, "=" + wrap_sp(v.text))
    elif isinstance(v, str) and v.startswith("="):
        cell.value = "=" + wrap_sp(v)
for tc in tp_table.tableColumns:
    if tc.name == "SP" and tc.calculatedColumnFormula is not None:
        tc.calculatedColumnFormula.attr_text = wrap_sp(tc.calculatedColumnFormula.attr_text)

# ---------------------------------------------------------------- Summary (first sheet)
if "Summary" in wb.sheetnames:
    del wb["Summary"]
for extra in cfg.get("drop_sheets", ["Update Notes"]):
    if extra in wb.sheetnames:
        del wb[extra]
sm = wb.create_sheet("Summary", 0)
band_labels = [f"GT <{int(x)}" for x in gt_starts] + [f"GT {int(gt_starts[-1])}+"]
nb = len(band_labels)
groups = [
    ("", ["Brand", "Category", "Source", "Portal Level", "Rate-card Level"]),
    ("GT Charges (Rs) by List Price", band_labels),
    ("Return Fee (Rs)", ["L", "Z", "N"]),
    ("Commission term", ["Start", "End", "Days Left"]),
    ("Fixed Fee term (incentive)", ["Start", "End", "Days Left", "Max Incentive"]),
    ("Seller Marketing", ["%", "Basis", "End", "Days Left"]),
]
pos, col = {}, 1
for title, hs in groups:
    for h in hs:
        pos[(title, h)] = col
        col += 1
ncols = col - 1
# all events in one list: TP windows (per style) and rate-card terms (per Brand-Category)
events = {}  # (type, cohort, start, end) -> {"items": set(), "opted": set()}
for t in tp_rows:
    ev = events.setdefault(("TP (Transfer Price)", t["cohort"], t["start"], t["end"]), {"items": set(), "opted": set()})
    ev["items"].add(t["style"])
    if t["optin"]:
        ev["opted"].add(t["style"])
for b, c, _g in keys:
    f = rc.get((b, c), {})
    for tk, label in (("ff", "Fixed Fee incentive term"), ("com", "Commission term"), ("mkt", "Seller Marketing term")):
        st, en = (to_date(x) for x in f.get(tk, (None, None)))
        if en and en.year >= 2900:  # rate card placeholder for "no end"
            en = None
        if st or en:
            events.setdefault((label, "Brand-Category", st, en), {"items": set(), "opted": set()})["items"].add((b, c))
FAR = dt.datetime(2100, 1, 1)
N_HEAD = 10
ev_title = N_HEAD + 3
ev_hdr, ev_first = ev_title + 1, ev_title + 2
ev_last = ev_first + max(len(events), 1) - 1
hdr_row = ev_last + 3
first = hdr_row + 1
last = first + n - 1
sm["A1"] = cfg.get("summary_title", "Seller {seller_id}").format(seller_id=cfg.get("seller_id", ""))
sm["A1"].font = Font(bold=True, size=14, color=theme.header_rgb)
col = 1
for title, hs in groups:
    if title:
        sm.merge_cells(start_row=hdr_row - 1, start_column=col, end_row=hdr_row - 1, end_column=col + len(hs) - 1)
        style_header(sm.cell(hdr_row - 1, col, title))
    for h in hs:
        cell = sm.cell(hdr_row, col, h)
        style_header(cell)
        cell.border = BOX
        col += 1
for i, (b, c, g) in enumerate(keys):
    r = first + i
    key = f'$A{r}&"-"&$B{r}&"-"&"{g}"'
    f, d = rc.get((b, c), {}), data[(b, c)]
    vals = [b, c, source[(b, c)],
            f'=IFERROR(INDEX(GT_Charges[Portal Level],MATCH({key},GT_Keys,0)),"")',
            f'=IFERROR(INDEX(Commission_Levels,MATCH({key},Commission_Keys,0)),"")']
    vals += [f'=IFERROR(INDEX(GT_Rates,MATCH({key},GT_Keys,0),{j + 1}),"")' for j in range(nb)]
    vals += [f'=IFERROR(VLOOKUP($E{r},Return_Fee,{j + 2},0),"")' for j in range(3)]
    for tk in ("com", "ff"):
        s, e = f.get(tk, (None, None))
        vals += [to_date(s), to_date(e), None]
        if tk == "ff":
            vals.append(f.get("ff_incentive"))
    vals += [f.get("mkt_pct"), f.get("mkt_basis"), to_date(f.get("mkt", (None, None))[1]), None]
    for j, v in enumerate(vals, 1):
        cell = sm.cell(r, j, v)
        cell.border = BOX
        if j > 3:
            cell.alignment = Alignment(horizontal="center")
        if hasattr(v, "year"):
            cell.number_format = "dd-mmm-yyyy"
    sm.cell(r, pos[("Seller Marketing", "%")]).number_format = "0%"
    if source[(b, c)] != "Rate card file":
        sm.cell(r, 3).fill = theme.flag_fill
    if note_for(b, c):
        flag(sm, r, [1, 2], note_for(b, c))
red = Font(bold=True, color=cfg.get("alert_font", "C00000"))
alert_days = cfg.get("alert_days", [15, 45])
for title in ("Commission term", "Fixed Fee term (incentive)", "Seller Marketing"):
    e_col = get_column_letter(pos[(title, "End")])
    d_idx = pos[(title, "Days Left")]
    d_col = get_column_letter(d_idx)
    for r in range(first, last + 1):
        sm.cell(r, d_idx, f'=IF({e_col}{r}="","",INT({e_col}{r}-TODAY()))').number_format = "0"
    rng = f"{d_col}{first}:{d_col}{last}"
    sm.conditional_formatting.add(rng, FormulaRule(
        formula=[f"AND(ISNUMBER({d_col}{first}),{d_col}{first}<={alert_days[0]})"], fill=theme.fill(0.45), font=red))
    sm.conditional_formatting.add(rng, FormulaRule(
        formula=[f"AND(ISNUMBER({d_col}{first}),{d_col}{first}<={alert_days[-1]})"], fill=theme.fill(0.75)))
sm.cell(ev_title, 1, "Events - TP (per style, from the portal) and rate-card terms (per Brand-Category, from the "
                     "rate card export); sorted by end date, refreshed on every run").font = theme.accent_font
ev_cols = ["Event Type", "Applies to", "From", "To", "Status", "Days Left", "Styles / Brand-Categories", "Opted-in styles"]
for j, h in enumerate(ev_cols, 1):
    cell = sm.cell(ev_hdr, j, h)
    style_header(cell)
    cell.border = BOX
for i, ((etype, coh, st, en), ev) in enumerate(sorted(events.items(),
                                                       key=lambda kv: (kv[0][3] or FAR, kv[0][2] or FAR, kv[0][0]))):
    r = ev_first + i
    is_tp = etype.startswith("TP")
    vals = [etype, coh, st, en if en else "No end date",
            f'=IF(AND(N(C{r})>0,TODAY()<C{r}),"Upcoming",IF(AND(N(D{r})>0,TODAY()>INT(N(D{r}))),"Ended","Running"))',
            f'=IF(N(D{r})=0,"",INT(D{r})-TODAY())',
            f'{len(ev["items"])} {"styles" if is_tp else "Brand-Categories"}', len(ev["opted"]) if is_tp else ""]
    for j, v in enumerate(vals, 1):
        cell = sm.cell(r, j, v)
        cell.border = BOX
        if j in (3, 4):
            cell.number_format = "dd-mmm-yyyy"
        if j > 2:
            cell.alignment = Alignment(horizontal="center")
if not events:
    sm.cell(ev_first, 1, "No events found (anchors file / rate card export missing)").border = BOX
ev_rng = f"F{ev_first}:F{ev_last}"
sm.conditional_formatting.add(ev_rng, FormulaRule(
    formula=[f"AND(ISNUMBER(F{ev_first}),F{ev_first}<=3)"], fill=theme.fill(0.45), font=Font(bold=True, color="C00000")))
sm.conditional_formatting.add(ev_rng, FormulaRule(
    formula=[f"AND(ISNUMBER(F{ev_first}),F{ev_first}<=7)"], fill=theme.fill(0.75)))
head = [
    ("Next running TP event ends (TP rates stop for its styles)",
     f'=IFERROR(IF(_xlfn.MINIFS(D{ev_first}:D{ev_last},E{ev_first}:E{ev_last},"Running",'
     f'A{ev_first}:A{ev_last},"TP*")=0,"",_xlfn.MINIFS(D{ev_first}:D{ev_last},E{ev_first}:E{ev_last},"Running",'
     f'A{ev_first}:A{ev_last},"TP*")),"")'),
    ("Next event of any type ends",
     f'=IFERROR(IF(_xlfn.MINIFS(D{ev_first}:D{ev_last},E{ev_first}:E{ev_last},"Running")=0,"",'
     f'_xlfn.MINIFS(D{ev_first}:D{ev_last},E{ev_first}:E{ev_last},"Running")),"")'),
    ("Next event starts",
     f'=IFERROR(IF(_xlfn.MINIFS(C{ev_first}:C{ev_last},E{ev_first}:E{ev_last},"Upcoming")=0,"",'
     f'_xlfn.MINIFS(C{ev_first}:C{ev_last},E{ev_first}:E{ev_last},"Upcoming")),"")'),
    ("Next Fixed Fee incentive term end", f"=MIN({get_column_letter(pos[('Fixed Fee term (incentive)', 'End')])}{first}:"
                                           f"{get_column_letter(pos[('Fixed Fee term (incentive)', 'End')])}{last})"),
    ("Next Commission term end", f"=MIN({get_column_letter(pos[('Commission term', 'End')])}{first}:"
                                  f"{get_column_letter(pos[('Commission term', 'End')])}{last})"),
    ("Next Seller Marketing term end", f"=MIN({get_column_letter(pos[('Seller Marketing', 'End')])}{first}:"
                                        f"{get_column_letter(pos[('Seller Marketing', 'End')])}{last})"),
    ("Calculator Rate Card Mode (change in 'Parameter Incentive'!B1)", "=RateCard_Mode"),
    ("Pricing Date used for incentive term check", "=Pricing_Date"),
    ("Portal data fetched (anchors / TP events, sheet 'Style Anchor')", "='Style Anchor'!B1"),
]
assert len(head) <= N_HEAD
for i, (label, formula) in enumerate(head, 2):
    sm.cell(i, 1, label).font = Font(bold=True)
    cell = sm.cell(i, 3, formula)
    cell.font = theme.accent_font
    cell.number_format = "@" if "Mode" in label or "fetched" in label else "dd-mmm-yyyy"
    if "term end" in label or "ends" in label:
        sm.cell(i, 4, f'=IF(N(C{i})=0,"",INT(C{i})-TODAY()&" days left")')
    elif "event starts" in label:
        sm.cell(i, 4, f'=IF(N(C{i})=0,"",C{i}-TODAY()&" days to go")')
sm.freeze_panes = sm.cell(first, 3)
sm.auto_filter.ref = f"A{hdr_row}:{get_column_letter(ncols)}{last}"
widths = {"A": 40, "B": 14, "C": 25, "D": 16, "E": 14}
for k, w in widths.items():
    sm.column_dimensions[k].width = w
date_cols = {pos[(t, h)] for t in ("Commission term", "Fixed Fee term (incentive)", "Seller Marketing")
             for h in ("Start", "End") if (t, h) in pos}
for j in range(6, ncols + 1):
    sm.column_dimensions[get_column_letter(j)].width = 13 if j in date_cols else 10
sm.row_dimensions[hdr_row].height = 30

wb.calculation.fullCalcOnLoad = True
backup = None
if SRC == DST:
    import datetime as _dt
    import shutil
    hist = os.path.join(os.path.dirname(DST), "history")
    os.makedirs(hist, exist_ok=True)
    stem, ext = os.path.splitext(os.path.basename(DST))
    backup = os.path.join(hist, f"{stem} {_dt.datetime.now():%Y-%m-%d %H%M%S}{ext}")
    try:
        open(DST, "r+b").close()  # fails if the calculator is open in Excel
    except PermissionError:
        raise SystemExit(f"{DST} is open in Excel - close it and run again (nothing was changed)")
    shutil.copy2(DST, backup)
wb.save(DST)

# ---------------------------------------------------------------- log (instead of a notes sheet)
log += [
    f"Calculator in : {SRC}", f"Calculator out: {DST}", f"Previous copy : {backup or '- (first run from template)'}",
    f"Portal data   : {resolve(cfg, 'portal_data_file')}  ({meta.get('fetched', '')})",
    f"Rate card     : {rate_file or '-'}", f"Logistics PDF : {fees.source}",
    f"Anchors       : {anchor_file or '- (no portal_anchors file: incentive applied without style anchor)'}"
    f"  ({anchor_meta.get('fetched', '')})  incentive styles: {len(anchors)}, in calculator: {len(anchor_rows)}"
    f"  | TP windows in calculator: {len(tp_rows)}",
    f"Keys          : {len(keys)}  | slabs: {', '.join(slot_hdr)}  | GT bands: {', '.join(band_hdr)}",
    "From portal (not in rate card file): " + ", ".join(f"{b}-{c}" for (b, c), s in sorted(source.items()) if s.startswith("Portal")),
    "No data: " + ", ".join(f"{b}-{c}" for (b, c), s in sorted(source.items()) if s == "No data"),
    "Proxy (style invalid): " + ", ".join(f"{b}-{c}" for (b, c), d in sorted(data.items()) if d["status"] == "PROXY"),
    "Removed from Parameter (not in styles file): " + ", ".join(removed),
]
log += [f"Style rows added from styles file: {s} = {n_rows} (fill SKU / TP / Return %)"
        for s, n_rows in prefilled.items() if n_rows]
_brands = sorted({b for b, _c, _g in keys}, key=str.lower)
log += [
    "Royalty (MFB brands): " + ", ".join(b for b in _brands if is_mfb(b)),
    "No royalty (owned brands): " + ", ".join(b for b in _brands if brand_types.get(b.lower()) == "EXTERNAL"),
]
_calc_styles = {str(tp.cell(r, 1).value).strip() for r in range(2, tp.max_row + 1) if tp.cell(r, 1).value is not None}
_anchored = sum(1 for a in anchors if str(a["style"]) in _calc_styles)
log.append(f"Styles in TP TO SP with an incentive anchor: {_anchored} of {len(_calc_styles)}")
if anchor_meta.get("fetched"):
    _age = (cfg["_today"] - dt.date.fromisoformat(anchor_meta["fetched"][:10])).days
    if _age > 7:
        log.append(f"WARNING: anchors are {_age} days old - run the anchors-only scan (events change them)")
_unknown = [b for b in _brands if b.lower() not in brand_types]
if _unknown:
    log.append("Brand type unknown, no royalty applied (add to mfb_brands in config.json if MFB): " + ", ".join(_unknown))
log_path = output_path(cfg, "log_output", "logs/update_log_{date}.txt")
os.makedirs(os.path.dirname(log_path), exist_ok=True)
with open(log_path, "w", encoding="utf-8") as fh:
    fh.write("\n".join(log) + "\n")
print("\n".join(log))
