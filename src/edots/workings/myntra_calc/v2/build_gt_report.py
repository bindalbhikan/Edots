"""GT charge report (Brand x Category, by price) for ANY seller account.

    python tools/build_gt_report.py accounts/<seller_id>

Uses portal_data_file (portal scan) + logistics_rate_card_pdf (return fee) from config.json.
Price points: report_min_price .. report_max_price step report_step (config).
Output: output/<gt_report_output>
"""
import os
import sys

import openpyxl
from openpyxl.comments import Comment
from openpyxl.styles import Alignment, Border, Font, Side
from openpyxl.utils import get_column_letter

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from myntra_common import (Theme, ReturnFees, find_calculator, load_config, output_path, read_portal,  # noqa: E402
                           read_styles, resolve, value_at)

if len(sys.argv) < 2:
    raise SystemExit(__doc__)
cfg = load_config(sys.argv[1])
styles = read_styles(resolve(cfg, "styles_file"))
meta, portal = read_portal(resolve(cfg, "portal_data_file"))
fees = ReturnFees(resolve(cfg, "logistics_rate_card_pdf"))
final_calc = output_path(cfg, "calculator_output", "Calculator {seller_id}.xlsx")
calc_file = (final_calc if os.path.exists(final_calc)
             else find_calculator({**cfg, "calculator_file": cfg.get("calculator_template", "")}, required=False))
theme = Theme(openpyxl.load_workbook(calc_file) if calc_file else openpyxl.Workbook(), cfg)
p_min = int(cfg.get("report_min_price", meta.get("min_sp", 100)))
p_max = int(cfg.get("report_max_price", meta.get("max_sp", 2000)))
step = int(cfg.get("report_step", meta.get("step", 50)))
DST = output_path(cfg, "gt_report_output", "GT_Report_{seller_id}.xlsx")

thin = Side(style="thin", color=theme.tint(0.6))
BOX = Border(left=thin, right=thin, top=thin, bottom=thin)
rows = sorted(styles, key=lambda r: (r[0].lower(), r[1].lower()))
entries = [(b, c, sid, portal.get((b, c))) for b, c, sid in rows]
edges = sorted({int(x) for *_, e in entries if e for x, _ in e["G"] if 0 < x <= p_max})
bands = list(zip([p_min] + edges, [x - 1 for x in edges] + [p_max]))
points = list(range(p_min, p_max + 1, step))


def header(ws, cols, row=1):
    for i, h in enumerate(cols, 1):
        c = ws.cell(row, i, h)
        c.fill, c.font, c.border = theme.header_fill, theme.header_font, BOX
        c.alignment = Alignment(horizontal="center", vertical="center", wrap_text=True)
    ws.freeze_panes = ws.cell(row + 1, 1)


def body(ws, r, values, center_from):
    for j, v in enumerate(values, 1):
        c = ws.cell(r, j, v)
        c.border = BOX
        if j >= center_from:
            c.alignment = Alignment(horizontal="center")


def mark(ws, r, e, ncols=2):
    if not e or e["status"] != "OK":
        for j in range(1, ncols + 1):
            ws.cell(r, j).fill = theme.flag_fill
        ws.cell(r, 2).comment = Comment(
            "Proxy values (style invalid on portal)" if e else "No portal data - fix style id and rescan", "gt_report")


wb = openpyxl.Workbook()
ws = wb.active
ws.title = "GT Charges"
cols = ["Brand", "Category", "Style ID", "Portal Level", "Return Level"] + \
       [f"Rs {a}-{b}" if a != b else f"Rs {a}" for a, b in bands] + ["Return Fee L", "Return Fee Z", "Return Fee N"]
header(ws, cols)
for r, (b, c, sid, e) in enumerate(entries, 2):
    lvl = e["level"] if e else None
    label = fees.label_for(lvl)
    vals = [b, c, sid, int(lvl) if lvl else None, label] + [value_at(e["G"], a) if e else None for a, _ in bands]
    body(ws, r, vals + list(fees.fee_for(label)), 3)
    mark(ws, r, e)
for i, w in enumerate([14, 13, 11, 11, 13] + [12] * len(bands) + [12, 12, 12], 1):
    ws.column_dimensions[get_column_letter(i)].width = w

ws2 = wb.create_sheet("GT by Price Point")
header(ws2, ["Brand", "Category", "Style ID", "Portal Level"] + [f"SP {p}" for p in points])
for r, (b, c, sid, e) in enumerate(entries, 2):
    body(ws2, r, [b, c, sid, int(e["level"]) if e and e["level"] else None] +
         [value_at(e["G"], p) if e else None for p in points], 4)
    mark(ws2, r, e)
ws2.freeze_panes = "E2"
for i in range(1, 5 + len(points)):
    ws2.column_dimensions[get_column_letter(i)].width = 14 if i <= 2 else 8

ws3 = wb.create_sheet("Data (long)")
header(ws3, ["Brand", "Category", "Style ID", "Portal Level", "Selling Price", "GT Fee"])
r = 2
for b, c, sid, e in entries:
    for p in points:
        body(ws3, r, [b, c, sid, int(e["level"]) if e and e["level"] else None, p, value_at(e["G"], p) if e else None], 4)
        r += 1
ws3.auto_filter.ref = ws3.dimensions

wb.save(DST)
print("saved", DST, "| rows", len(entries), "| bands", bands)
