"""MYNTRA ORDER ID WISE VMS.xlsx: one sheet per month, one row per SLA date.

Layout of every month sheet (kept exactly as the hand-made ones):
  row 1  month title (merged over all columns)
  row 2  TLPL | MMRJ | BOAT | EXIM | TOTAL  (each merged over 3 columns; no EXIM before NOV-26)
  row 3  DATE, then ORDER COUNT / VMS COUNT / % per group
  row 4+ one row per day of the month, then a TOTAL row with SUBTOTALs
The groups are found by row 2; a channel a sheet does not have yet is added before TOTAL when the
sheet is written (EXIM, 3 Dec 2026). A new month's sheet is copied from the latest month sheet, so fonts, borders,
widths and merges carry over. A hidden sheet keeps the order id -> Myntra AWB
pairs read from shipping labels, so a label is decoded only once.
"""
from __future__ import annotations

import calendar
import copy
import re
from datetime import date

from openpyxl import load_workbook
from openpyxl.utils import get_column_letter

FIRST_ROW = 4
AWB_SHEET = "_myntra_awb"
NO_VMS_SHEET = "NO VMS"
NO_VMS_HEADER = ["DATE", "CHANNEL CODE", "AWB", "REMARK"]
ERP_NO_VMS_SHEET = "ERP NO VMS"
MONTHS = {m.upper(): i for i, m in enumerate(calendar.month_abbr) if m}
MONTHS.update({m.upper(): i for i, m in enumerate(calendar.month_name) if m})
MONTHS["SEPT"] = 9


def erp_sheet_name(year: int, month: int) -> str:
    """The ERP vs VMS month sheet, e.g. 'ERP VS VMS NOV-26'."""
    return f"ERP VS VMS {calendar.month_abbr[month].upper()}-{year % 100:02d}"


def group_cols(ws) -> dict[str, int]:
    """Channel code (and TOTAL) -> its ORDER COUNT column; VMS COUNT and % are the next two."""
    return {str(ws.cell(2, c).value).strip().upper(): c for c in range(2, ws.max_column + 1) if ws.cell(2, c).value}


def sheet_month(name: str) -> tuple[int, int] | None:
    m = re.fullmatch(r"([A-Za-z]+)[-_ ]?(\d{2}|\d{4})", name.strip())
    if not m or m.group(1).upper() not in MONTHS:
        return None
    year = int(m.group(2))
    return (year + 2000 if year < 100 else year), MONTHS[m.group(1).upper()]


class VmsWorkbook:
    def __init__(self, path, codes=()):
        """codes: the Myntra accounts of this run; one a month sheet does not have yet gets its columns."""
        self.path = path
        self.codes = list(codes)
        self.wb = load_workbook(path)

    # ---------------------------------------------------------------- awb cache
    def awb_cache(self) -> dict[str, str]:
        if AWB_SHEET not in self.wb.sheetnames:
            return {}
        ws = self.wb[AWB_SHEET]
        return {str(r[0]): str(r[2]) for r in ws.iter_rows(min_row=2, values_only=True) if r[0] and r[2]}

    def save_awb_cache(self, rows: list[tuple[str, str, str]]) -> None:
        if AWB_SHEET in self.wb.sheetnames:
            ws = self.wb[AWB_SHEET]
        else:
            ws = self.wb.create_sheet(AWB_SHEET)
            ws.append(["Order Id", "Courier AWB", "Myntra AWB"])
            ws.sheet_state = "hidden"
        known = {str(r[0]) for r in ws.iter_rows(min_row=2, values_only=True) if r[0]}
        for row in rows:
            if row[0] not in known:
                ws.append(list(row))

    # ---------------------------------------------------------------- month sheets
    def month_sheet(self, year: int, month: int):
        for ws in self.wb.worksheets:
            if sheet_month(ws.title) == (year, month):
                break
        else:
            ws = self._new_month_sheet(year, month)
        for code in self.codes:
            if code not in group_cols(ws):
                self._add_group(ws, code)
        return ws

    def _add_group(self, ws, code: str) -> None:
        """Three columns for a new channel before TOTAL, looking like the channel before it."""
        at = group_cols(ws)["TOTAL"]
        last = ws.max_row
        for merged in [m for m in ws.merged_cells.ranges if m.max_col >= at]:
            ws.unmerge_cells(str(merged))
        for r in range(1, last + 1):
            for c in range(at + 2, at - 1, -1):
                old, new = ws.cell(r, c), ws.cell(r, c + 3)
                new.value, new._style = old.value, copy.copy(old._style)
                old.value, old._style = ws.cell(3, c - 3).value if r == 3 else None, copy.copy(ws.cell(r, c - 3)._style)
        for c in range(at + 2, at - 1, -1):
            width = ws.column_dimensions[get_column_letter(c)].width
            ws.column_dimensions[get_column_letter(c + 3)].width = width
            ws.column_dimensions[get_column_letter(c)].width = ws.column_dimensions[get_column_letter(c - 3)].width
        ws.cell(2, at).value = code
        ws.merge_cells(start_row=1, start_column=1, end_row=1, end_column=at + 5)
        for c in (at, at + 3):
            ws.merge_cells(start_row=2, start_column=c, end_row=2, end_column=c + 2)
        for r in range(FIRST_ROW, last + 1):
            if isinstance(_as_date(ws.cell(r, 1).value), date):
                self._write_formulas(ws, r)
            elif str(ws.cell(r, 1).value or "").strip().upper() == "TOTAL":
                self._write_totals(ws, r)

    def _template(self):
        months = [(sheet_month(ws.title), ws) for ws in self.wb.worksheets if sheet_month(ws.title)]
        if not months:
            raise RuntimeError("No month sheet (like OCT-26) to copy the layout from")
        return max(months, key=lambda x: x[0])[1]

    def _new_month_sheet(self, year: int, month: int):
        tpl = self._template()
        total_row = next(r for r in range(FIRST_ROW, tpl.max_row + 1)
                         if str(tpl.cell(r, 1).value or "").strip().upper() == "TOTAL")
        ncols = group_cols(tpl)["TOTAL"] + 2
        day_style = [copy.copy(tpl.cell(FIRST_ROW, c)._style) for c in range(1, ncols + 1)]
        total_style = [copy.copy(tpl.cell(total_row, c)._style) for c in range(1, ncols + 1)]
        height = tpl.row_dimensions[FIRST_ROW].height

        ws = self.wb.copy_worksheet(tpl)
        ws.title = f"{calendar.month_abbr[month].upper()}-{year % 100:02d}"
        # keep month sheets together, in date order, before CODE and hidden sheets
        self.wb.move_sheet(ws, offset=self.wb.index(tpl) + 1 - self.wb.index(ws))
        ws.delete_rows(FIRST_ROW, ws.max_row)
        ws["A1"].value = date(year, month, 1)

        days = calendar.monthrange(year, month)[1]
        for i in range(days):
            r = FIRST_ROW + i
            self._write_formulas(ws, r)
            ws.cell(r, 1).value = date(year, month, i + 1)
            for c in range(1, ncols + 1):
                ws.cell(r, c)._style = copy.copy(day_style[c - 1])
            ws.row_dimensions[r].height = height
        last = FIRST_ROW + days - 1
        t = last + 1
        ws.cell(t, 1).value = "TOTAL"
        self._write_totals(ws, t)
        for c in range(1, ncols + 1):
            ws.cell(t, c)._style = copy.copy(total_style[c - 1])
        return ws

    @staticmethod
    def _write_formulas(ws, r: int) -> None:
        cols = group_cols(ws)
        total = cols.pop("TOTAL")
        for k in (0, 1):
            ws.cell(r, total + k).value = "=" + "+".join(f"{get_column_letter(c + k)}{r}" for c in cols.values())
        for c in (*cols.values(), total):
            ws.cell(r, c + 2).value = f"=IFERROR({get_column_letter(c + 1)}{r}/{get_column_letter(c)}{r},0)"

    @staticmethod
    def _write_totals(ws, t: int) -> None:
        for c in group_cols(ws).values():
            a, b = get_column_letter(c), get_column_letter(c + 1)
            ws.cell(t, c).value = f"=SUBTOTAL(9,{a}{FIRST_ROW}:{a}{t - 1})"
            ws.cell(t, c + 1).value = f"=SUBTOTAL(9,{b}{FIRST_ROW}:{b}{t - 1})"
            ws.cell(t, c + 2).value = f"=IFERROR({b}{t}/{a}{t},0)"

    def blank_days(self, first: date, upto: date) -> list[date]:
        """Days first..upto of the existing month sheets with a blank ORDER COUNT or VMS COUNT cell of any code of
        this run (a missed run, or a channel added mid-month): the run counts them again, so a day with no orders
        shows 0 instead of a blank (owner, 8 Dec 2026). Month sheets that do not exist are not created here."""
        out = []
        for ws in self.wb.worksheets:
            key = sheet_month(ws.title)
            if not key or (key[0], key[1]) < (first.year, first.month) or (key[0], key[1]) > (upto.year, upto.month):
                continue
            cols = group_cols(ws)
            for r in range(FIRST_ROW, ws.max_row + 1):
                d = _as_date(ws.cell(r, 1).value)
                if not isinstance(d, date) or not first <= d <= upto:
                    continue
                if any(code not in cols or ws.cell(r, cols[code] + k).value in (None, "")
                       for code in self.codes for k in (0, 1)):
                    out.append(d)
        return sorted(set(out))

    def write_day(self, day: date, counts: dict[str, tuple[int, int]], only_blank: bool = False) -> None:
        """counts: code -> (order count, vms count) for one SLA date. only_blank: fill blank cells only (a gap day
        found by blank_days keeps the numbers it already has)."""
        ws = self.month_sheet(day.year, day.month)
        row = None
        for r in range(FIRST_ROW, ws.max_row + 1):
            v = ws.cell(r, 1).value
            if hasattr(v, "date") and v.date() == day or v == day:
                row = r
                break
        if row is None:
            raise RuntimeError(f"No row for {day} in sheet {ws.title}")
        cols = group_cols(ws)
        for code in self.codes:
            for k, value in enumerate(counts.get(code, (0, 0))):
                cell = ws.cell(row, cols[code] + k)
                if not only_blank or cell.value in (None, ""):
                    cell.value = int(value)
        self._write_formulas(ws, row)

    # ---------------------------------------------------------------- NO VMS sheet
    def write_no_vms(self, dates: list[date], rows: list[tuple[date, str, str]]) -> None:
        """Replace the NO VMS rows of the given SLA dates with rows (date, code, awb)."""
        tpl = self._template()
        if NO_VMS_SHEET in self.wb.sheetnames:
            ws = self.wb[NO_VMS_SHEET]
            kept = [r for r in ws.iter_rows(min_row=2, values_only=True)
                    if r[0] is not None and _as_date(r[0]) not in set(dates)]
        else:
            ws = self.wb.create_sheet(NO_VMS_SHEET, index=self.wb.index(tpl) + 1)
            kept = []
        head_style = copy.copy(tpl.cell(3, 1)._style)
        body_style = [copy.copy(tpl.cell(FIRST_ROW, c)._style) for c in (1, 2, 2, 2)]
        all_rows = sorted([(_as_date(r[0]), r[1], r[2], r[3]) for r in kept]
                          + [(d, code, awb, "NO VMS") for d, code, awb in rows],
                          key=lambda r: (r[0], r[1] or "", r[2] or ""))
        ws.delete_rows(1, ws.max_row)
        for c, name in enumerate(NO_VMS_HEADER, start=1):
            cell = ws.cell(1, c, name)
            cell._style = copy.copy(head_style)
        for i, row in enumerate(all_rows, start=2):
            for c, value in enumerate(row, start=1):
                cell = ws.cell(i, c, value)
                cell._style = copy.copy(body_style[c - 1])
        for col, width in zip("ABCD", (12, 16, 20, 12)):
            ws.column_dimensions[col].width = width
        ws.freeze_panes = "A2"
        ws.auto_filter.ref = f"A1:D{max(len(all_rows) + 1, 2)}"

    # ---------------------------------------------------------------- ERP vs VMS sheets
    def _styles(self) -> dict:
        """Cell styles borrowed from the latest month sheet, so the ERP sheets look the same."""
        tpl = self._template()
        total_row = next((r for r in range(FIRST_ROW, tpl.max_row + 1)
                          if str(tpl.cell(r, 1).value or "").strip().upper() == "TOTAL"), FIRST_ROW)
        pick = lambda r, c: copy.copy(tpl.cell(r, c)._style)
        return {"title": pick(1, 1), "group": pick(2, 2), "head": pick(3, 2), "date": pick(FIRST_ROW, 1),
                "num": pick(FIRST_ROW, 2), "pct": pick(FIRST_ROW, 4), "total": pick(total_row, 2),
                "total_label": pick(total_row, 1), "total_pct": pick(total_row, 4), "tpl": tpl}

    def write_erp_month(self, year: int, month: int, per_day: dict, codes: list[str], upto: date) -> None:
        """'ERP VS VMS MON-YY': one row per day from the 1st to `upto`, per channel the parcels
        packed in the ERP, how many have a VMS scan, and the %; a TOTAL row closes it.
        The sheet is rebuilt on every run from the sources."""
        name = erp_sheet_name(year, month)
        st = self._styles()
        if name in self.wb.sheetnames:
            idx = self.wb.index(self.wb[name])
            del self.wb[name]
        else:
            anchor = self.wb[NO_VMS_SHEET] if NO_VMS_SHEET in self.wb.sheetnames else st["tpl"]
            idx = self.wb.index(anchor) + 1
        ws = self.wb.create_sheet(name, index=idx)
        groups = codes + ["TOTAL"]
        ncol = 1 + 3 * len(groups)
        put = lambda r, c, v, style: setattr(ws.cell(r, c, v), "_style", copy.copy(st[style]))

        put(1, 1, f"ERP vs VMS · {calendar.month_name[month]} {year} · 1-{upto.day}", "title")
        ws.merge_cells(start_row=1, start_column=1, end_row=1, end_column=ncol)
        put(2, 1, "", "group")
        put(3, 1, "DATE", "head")
        for g, group in enumerate(groups):
            col = 2 + 3 * g
            put(2, col, group, "group")
            for k in (1, 2):
                put(2, col + k, None, "group")
            ws.merge_cells(start_row=2, start_column=col, end_row=2, end_column=col + 2)
            for k, label in enumerate(("ERP", "VMS", "%")):
                put(3, col + k, label, "head")

        days = [date(year, month, d) for d in range(1, upto.day + 1)]
        sums = {g: [0, 0] for g in groups}
        for i, day in enumerate(days):
            r = FIRST_ROW + i
            put(r, 1, day, "date")
            counts = per_day.get(day, {})
            total = [sum(counts.get(c, [0, 0])[0] for c in codes), sum(counts.get(c, [0, 0])[1] for c in codes)]
            for g, group in enumerate(groups):
                erp, vms = total if group == "TOTAL" else counts.get(group, [0, 0])
                sums[group][0] += erp
                sums[group][1] += vms
                col = 2 + 3 * g
                put(r, col, erp, "num")
                put(r, col + 1, vms, "num")
                put(r, col + 2, (vms / erp) if erp else 0, "pct")
                ws.cell(r, col + 2).number_format = "0.0%"
        t = FIRST_ROW + len(days)
        put(t, 1, "TOTAL", "total_label")
        for g, group in enumerate(groups):
            col = 2 + 3 * g
            erp, vms = sums[group]
            put(t, col, erp, "total")
            put(t, col + 1, vms, "total")
            put(t, col + 2, (vms / erp) if erp else 0, "total_pct")
            ws.cell(t, col + 2).number_format = "0.0%"
        ws.column_dimensions["A"].width = 12
        for c in range(2, ncol + 1):
            ws.column_dimensions[get_column_letter(c)].width = 8
        ws.freeze_panes = "B4"

    def erp_month_days(self, year: int, month: int, codes: list[str]) -> dict:
        """{date: {code: [erp, vms]}} as the 'ERP VS VMS MON-YY' sheet has them (empty if no sheet)."""
        name = erp_sheet_name(year, month)
        if name not in self.wb.sheetnames:
            return {}
        ws = self.wb[name]
        col = {str(ws.cell(2, c).value).strip(): c for c in range(2, ws.max_column + 1) if ws.cell(2, c).value}
        out = {}
        for r in range(FIRST_ROW, ws.max_row + 1):
            d = _as_date(ws.cell(r, 1).value)
            if not isinstance(d, date):
                continue
            out[d] = {c: ([_as_int(ws.cell(r, col[c]).value), _as_int(ws.cell(r, col[c] + 1).value)]
                          if c in col else [0, 0]) for c in codes}
        return out

    def write_erp_no_vms(self, first: date, upto: date, rows: list[dict]) -> None:
        """'ERP NO VMS': packed in the ERP, no VMS scan. Rows dated first..upto are replaced;
        the others stay as they were."""
        header = ["DATE", "CHANNEL CODE", "AWB", "PACKED BY", "VOUCHER", "SKU"]
        st = self._styles()
        if ERP_NO_VMS_SHEET in self.wb.sheetnames:
            ws = self.wb[ERP_NO_VMS_SHEET]
            kept = [list(r[:6]) for r in ws.iter_rows(min_row=2, values_only=True)
                    if r and r[0] is not None and not (first <= _as_date(r[0]) <= upto)]
        else:
            names = self.wb.sheetnames
            after = next((n for n in reversed(names) if n.startswith("ERP VS VMS")), NO_VMS_SHEET)
            ws = self.wb.create_sheet(ERP_NO_VMS_SHEET, index=(names.index(after) + 1) if after in names else None)
            kept = []
        new = [[r["date"], r["code"], r["awb"], r["packed_by"], r["voucher"], r["skus"]] for r in rows]
        all_rows = sorted(kept + new, key=lambda r: (_as_date(r[0]), str(r[1] or ""), str(r[2] or "")))
        ws.delete_rows(1, ws.max_row)
        for c, name in enumerate(header, start=1):
            ws.cell(1, c, name)._style = copy.copy(st["head"])
        for i, row in enumerate(all_rows, start=2):
            for c, value in enumerate(row, start=1):
                ws.cell(i, c, value)._style = copy.copy(st["date"] if c == 1 else st["num"])
        for col, width in zip("ABCDEF", (12, 14, 20, 14, 20, 30)):
            ws.column_dimensions[col].width = width
        ws.freeze_panes = "A2"
        ws.auto_filter.ref = f"A1:F{max(len(all_rows) + 1, 2)}"

    def month_days(self, year: int, month: int) -> list[dict]:
        """[{date, codes: {code: [orders, vms]}}] for every filled day of a month sheet."""
        ws = next((w for w in self.wb.worksheets if sheet_month(w.title) == (year, month)), None)
        out = []
        cols = group_cols(ws) if ws is not None else {}
        for r in range(FIRST_ROW, (ws.max_row + 1) if ws is not None else FIRST_ROW):
            v = ws.cell(r, 1).value
            d = v.date() if hasattr(v, "date") else v
            if not isinstance(d, date):
                continue
            codes = {c: ([_as_int(ws.cell(r, cols[c]).value), _as_int(ws.cell(r, cols[c] + 1).value)]
                         if c in cols else [0, 0]) for c in self.codes}
            if any(o for o, _ in codes.values()):
                out.append({"date": d, "codes": codes})
        return out

    def month_totals(self, upto: date) -> dict[str, tuple[int, int]]:
        """Month-to-date (order count, vms count) per code, summed from the month sheet."""
        ws = self.month_sheet(upto.year, upto.month)
        out = {c: [0, 0] for c in self.codes}
        cols = group_cols(ws)
        for r in range(FIRST_ROW, ws.max_row + 1):
            v = ws.cell(r, 1).value
            d = v.date() if hasattr(v, "date") else v
            if not isinstance(d, date) or d > upto:
                continue
            for c in self.codes:
                out[c][0] += _as_int(ws.cell(r, cols[c]).value)
                out[c][1] += _as_int(ws.cell(r, cols[c] + 1).value)
        return {c: tuple(v) for c, v in out.items()}

    def save(self, path=None) -> None:
        self.wb.save(path or self.path)


def _as_date(v):
    return v.date() if hasattr(v, "date") else v


def _as_int(v) -> int:
    try:
        return int(v or 0)
    except (TypeError, ValueError):
        return 0
