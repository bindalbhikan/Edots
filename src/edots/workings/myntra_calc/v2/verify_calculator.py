"""Check the final calculator against the portal settlement calculator (by selling price).

    python tools/verify_calculator.py accounts/<seller_id> [portal_check_file]

Re-creates the calculator's SP TO TP math from the values in the final calculator - GT by List Price,
slab by Sell Price, Comm % / Fixed Fee = standard - active incentive, and the incentive only while the
List Price is <= the style's Max List Price ('Style Anchor' sheet) - and compares the
List Price with the portal: by default the selling price the portal gives for a gross settlement (TP rate
card included, like Update Pricing via Gross Settlement), or the settlement for a selling price (old check files).

portal_check_file (default: newest portal_data/portal_check_*.json) is written by
tools/portal_scan_console.js. Writes output/logs/verify_<date>.txt; exit code 1 when anything differs.
"""
import glob
import math
import json
import os
import sys

import openpyxl

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from myntra_common import CalcModel, _table, load_config, output_path, tp_limits  # noqa: E402

TOLERANCE = 0.05  # Rs - portal rounds commission / settlement to paise


def main():
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    cfg = load_config(sys.argv[1])
    gst = 1 + float(cfg.get("gst_rate", 0.18))
    calc = output_path(cfg, "calculator_output", "Calculator {seller_id}.xlsx")
    check = sys.argv[2] if len(sys.argv) > 2 else None
    if not check:
        hits = sorted(glob.glob(os.path.join(cfg["_account_dir"], "portal_data", "portal_check_*.json")),
                      key=os.path.getmtime)
        if not hits:
            raise SystemExit("no portal_data/portal_check_*.json - run tools/portal_scan_console.js first")
        check = hits[-1]
    data = json.load(open(check, encoding="utf-8"))
    portal, by_settlement = data["styles"], data.get("mode") == "by_settlement"

    wb = openpyxl.load_workbook(calc)
    model = CalcModel(wb, gst)
    max_lp, tp_lim = {}, {}
    extra = ({int(r[0]): (float(r[1]), float(r[2])) for r in _table(wb["Style Charges"], "Style_Charges")[1]
              if r[0] not in (None, "")} if "Style Charges" in wb.sheetnames else {})
    if "Style Anchor" in wb.sheetnames:
        sa = wb["Style Anchor"]
        hdr, rows = _table(sa, "Style_Anchor")
        si, mi = hdr.index("Style id"), hdr.index("Max List Price")
        max_lp = {int(r[si]): float(r[mi]) for r in rows if r[si] not in (None, "") and r[mi] is not None}
        if "TP_Windows" in sa.tables:
            th, trows = _table(sa, "TP_Windows")
            ci, fi = th.index("TP Comm %"), th.index("TP Fixed Fee")
            tp_lim = tp_limits([{"style": int(r[0]), "settlement": float(r[2]), "start": r[3], "end": r[4],
                                 "commission": float(r[ci] or 0), "fixed_fee": float(r[fi] or 0)}
                                for r in trows if r[0] not in (None, "")], model.pdate)

    out, bad = [f"Calculator : {calc}", f"Portal file: {check}  ({'gross settlement -> selling price' if by_settlement else 'selling price -> settlement'})",
                f"Mode={model.mode}  Pricing date={model.pdate}  incentive anchors={len(max_lp)}  "
                f"TP styles={len(tp_lim)}", ""], 0
    for key in sorted(portal, key=str.lower):
        brand, cat = key.split("#")[0].split("|", 1)  # "Brand|Category#style" = extra style of the same key
        style, points = int(portal[key]["style"]), portal[key]["points"]
        if (brand, cat) not in model:
            out.append(f"MISSING  {key}: not in calculator")
            bad += 1
            continue
        lim = max_lp.get(style)
        tl, tp = (tp_lim[style][0], tp_lim[style][1:]) if style in tp_lim else (None, None)
        diffs = []
        for pt in points:
            if by_settlement:  # portal selling price is the List Price rounded down
                st, portal_sp = pt[0], pt[1]
                lp = model.list_price_for((brand, cat), st, lim, tl, tp, extra.get(style, (0, 0)))
                mine = math.floor(lp + 1e-6) if lp is not None else None
                if mine != portal_sp:
                    diffs.append(f"settlement {st}: calc SP {mine} vs portal {portal_sp} ({pt[2] or 'card ?'})")
            else:
                lp, portal_st = pt[0], pt[1]
                mine = model.settlement((brand, cat), lp, lim, tl, tp, extra.get(style, (0, 0)))
                if abs(mine - portal_st) > TOLERANCE:
                    diffs.append(f"LP {lp}: calc {mine:.2f} vs portal {portal_st:.2f} ({mine - portal_st:+.2f})")
        tag = (f"{key} (style {style}{', max list price ' + str(lim) if lim else ''}"
               f"{', TP limit ' + str(tl) if tl else ''})")
        if diffs:
            bad += 1
            out.append(f"MISMATCH {tag}: {len(diffs)} of {len(points)} prices")
            out += ["    " + d for d in diffs[:12]] + ([f"    ... {len(diffs) - 12} more"] if len(diffs) > 12 else [])
        else:
            out.append(f"OK       {tag}: {len(points)} prices match")
    out += ["", f"Result: {len(portal) - bad} OK, {bad} mismatch"]
    log = output_path(cfg, "verify_output", "logs/verify_{date}.txt")
    os.makedirs(os.path.dirname(log), exist_ok=True)
    with open(log, "w", encoding="utf-8") as fh:
        fh.write("\n".join(out) + "\n")
    print("\n".join(out))
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
