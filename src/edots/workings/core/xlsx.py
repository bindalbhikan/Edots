"""New xlsx files written in one place (docs/CENTRALISE.md step 6), on xlsxwriter (docs/libraries: the fast
streaming writer, built for a big seller's rows). openpyxl stays only to edit an existing workbook in place.

    write_sheets(path, {"Sheet1": (headers, rows)}, bold_header=True, freeze=True, auto_width=True)

rows: dicts (read by header) or lists. Dates and times come out as Excel dates (yyyy-mm-dd hh:mm:ss); None and
NaN as empty cells; text is never turned into a number (but with numbers=True) or a link. A sheet name is cut to Excel's 31
characters without the characters it refuses.
"""
from __future__ import annotations

import math
import re
from datetime import date, datetime
from pathlib import Path

BAD = re.compile(r"[\\/*?:\[\]]")


# Excel's "Accent2" cell style (100% fill of the Office theme's Accent 2, which xlsxwriter's workbooks use) with bold
# white text: the owner's header style (24 Nov 2026)
ACCENT2_HEADER = {"bold": True, "font_color": "#FFFFFF", "bg_color": "#C0504D", "border": 1}


def sheet_name(name: str, taken: set[str]) -> str:
    """An Excel sheet name for `name`: refused characters out, 31 characters, unique in the workbook."""
    base = BAD.sub("-", str(name))[:31] or "Sheet"
    out, n = base, 2
    while out.lower() in {t.lower() for t in taken}:
        out, n = f"{base[:28]} {n}", n + 1
    return out


def _blank(v) -> bool:
    return v is None or (isinstance(v, float) and math.isnan(v)) or (type(v).__name__ in ("NaTType", "NAType"))


URL_LIMIT = 65_530                   # xlsxwriter's (Excel's) most links in one sheet; the rest stay text


def number_of(text: str) -> int | float | None:
    """The number a text is, when a number cell keeps it whole: no leading zero, no more than Excel's 15 digits."""
    t = text.strip()
    if not re.fullmatch(r"-?(0|[1-9][0-9]*)([.][0-9]+)?", t) or sum(c.isdigit() for c in t) > 15:
        return None
    return float(t) if "." in t else int(t)


def write_sheets(path, sheets: dict | list, *, bold_header: bool = False, freeze: bool | tuple[int, int] = False,
                 auto_width: bool = False, max_width: int = 60, autofilter: bool = False,
                 column_widths: list[tuple[int, int, float]] | None = None, links: bool = False,
                 header_format: dict | None = None, constant_memory: bool = False,
                 merges: dict[str, list] | None = None, date_format: str | None = None,
                 datetime_format: str | None = None, numbers: bool = False) -> Path:
    """{sheet: (headers, rows)} or [(sheet, headers, rows), ...] (a name may repeat) -> one xlsx at path (its
    folder made); the path. header_format: the header row's xlsxwriter format (e.g. ACCENT2_HEADER), else bold_header
    makes it bold. freeze: True = the header row, or (rows, columns); autofilter over the header and rows;
    column_widths: (first column, last column, width) each; links: a text starting with http(s):// as a clickable link.
    merges: sheet name -> merged ranges ((first row, first col), (last row, last col)), 0-based with the header as row
    0, as python-calamine's merged_cell_ranges gives them (an owner's sheet keeps its merged cells; not with
    constant_memory). date_format: the number format of a day (default yyyy-mm-dd); datetime_format: of a date with its time
    (default yyyy-mm-dd hh:mm:ss). numbers: a text that is a number becomes one (number_of), a whole number shows every
    digit, and what must stay text (a leading zero, over 15 digits) has no green triangle."""
    if merges and constant_memory:
        raise ValueError("merged cells cannot be written with constant_memory")
    import xlsxwriter
    from xlsxwriter.utility import xl_rowcol_to_cell
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    wb = xlsxwriter.Workbook(str(path), {"constant_memory": constant_memory, "strings_to_numbers": False, "strings_to_formulas": False,
                                         "strings_to_urls": False, "nan_inf_to_errors": True})
    head = (wb.add_format(header_format) if header_format else wb.add_format({"bold": True}) if bold_header else None)
    when = wb.add_format({"num_format": datetime_format or "yyyy-mm-dd hh:mm:ss"})
    day = wb.add_format({"num_format": date_format or "yyyy-mm-dd"})
    whole = wb.add_format({"num_format": "0"}) if numbers else None
    taken: set[str] = set()
    items = [(n, h, r) for n, (h, r) in sheets.items()] if isinstance(sheets, dict) else list(sheets)
    for name, headers, rows in items:
        ws = wb.add_worksheet(sheet_name(name, taken))
        merged = (merges or {}).get(name) or ()
        if merged:
            rows = [list(r) for r in rows]
        taken.add(ws.get_name())
        headers = list(headers)
        widths = [len(str(h)) for h in headers]
        for c, h in enumerate(headers):
            ws.write_string(0, c, str(h), head) if head else ws.write_string(0, c, str(h))
        n_links, last = 0, 0
        for r, row in enumerate(rows, 1):
            last = r
            values = [row.get(h) for h in headers] if isinstance(row, dict) else list(row)
            for c, v in enumerate(values):
                if _blank(v):
                    continue
                if numbers and isinstance(v, str) and (n := number_of(v)) is not None:
                    v = n
                if isinstance(v, datetime):
                    ws.write_datetime(r, c, v.replace(tzinfo=None), when)
                elif isinstance(v, date):
                    ws.write_datetime(r, c, datetime(v.year, v.month, v.day), day)
                elif isinstance(v, bool):
                    ws.write_boolean(r, c, v)
                elif isinstance(v, (int, float)) and not isinstance(v, bool):
                    ws.write_number(r, c, v, whole if float(v).is_integer() else None)
                elif links and isinstance(v, str) and v.startswith(("http://", "https://")) and n_links < URL_LIMIT \
                        and len(v) <= 2079:
                    ws.write_url(r, c, v)
                    n_links += 1
                else:
                    ws.write_string(r, c, str(v))
                if auto_width and c < len(widths):
                    widths[c] = max(widths[c], len(str(v)))
        if numbers and headers and last:
            ws.ignore_errors({"number_stored_as_text": f"A1:{xl_rowcol_to_cell(last, len(headers) - 1)}"})
        if freeze:
            ws.freeze_panes(*(freeze if isinstance(freeze, tuple) else (1, 0)))
        if autofilter and headers:
            ws.autofilter(0, 0, last, len(headers) - 1)
        if auto_width:
            for c, w in enumerate(widths):
                ws.set_column(c, c, min(w + 2, max_width))
        for first, end, width in column_widths or ():
            ws.set_column(first, end, width)
        cells = [list(headers)] + rows if merged else []
        for (r0, c0), (r1, c1) in merged:
            value = cells[r0][c0] if r0 < len(cells) and c0 < len(cells[r0]) else None
            ws.merge_range(r0, c0, r1, c1, "")
            if isinstance(value, datetime):
                ws.write_datetime(r0, c0, value.replace(tzinfo=None), when)
            elif isinstance(value, date):
                ws.write_datetime(r0, c0, datetime(value.year, value.month, value.day), day)
            elif not _blank(value):
                ws.write(r0, c0, value)
    wb.close()
    return path
