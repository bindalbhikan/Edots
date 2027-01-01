"""MasterSheet (1 AM daily): MASTER DATA of Drive AGENT WORK/MASTER SHEET/MasterSheet.xlsx updated by the owner's own
OMSGuru mapping tool (legacy.py = G:/My Drive/BINDAL EXPORTS/OMSGURU MAPPING/update_master.py, line for line; owner,
26 Nov 2026: "ye old tool he same to same use kar lo").

Its input/ folder = the files in AGENT WORK/MASTER SHEET/PORTAL SHEET + OMSGuru's channel listing mapping export,
pulled fresh; its supporting/ files = the owner's sheets in the workbook (MASTER SKU = Final Sku Sheet, FABRIC CODE,
LAUNCH DATE & SIZE COUNT). The one rule on top (owner): a listing in OMSGuru's export stays in MASTER DATA (also one
the tool used to park for having no sized SKU); a listing not in it is kept and marked in REMARK (3 Dec 2026): UNMAPPED
= still to be mapped, INACTIVE = off on the portal / delisted, UNMANAGED = on OMSGuru's UnManaged tab, blank =
OMSGuru has the same listing id under another channel of that portal. Listings of a channel Disabled in OMSGuru are not
added (rows already there stay). Nothing else. The workbook is written anew (xlsxwriter): MASTER DATA, then the owner's
sheets cell for cell with their merged cells. Drive keeps the old versions. Every working reads the file through workings/core/master_sheet.py.

No sheet on a guess: OMSGuru's export failing, empty, or far smaller than the sheet (MASTER_SHEET_MIN_SHARE, 0.7)
fails the run with nothing written.
"""
from __future__ import annotations

import argparse
import logging
import re
import shutil
import tempfile
from collections import Counter, defaultdict
from datetime import date, datetime
from pathlib import Path

from ..core import clients, telegram
from ..core import master_sheet as ms
from ..core.app import run_bot
from ..core.config import num, output_dir
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from . import legacy as L
from . import cost_sheet, first_inward, portal_files, status_sheet
from .xlcompat import load_workbook

log = logging.getLogger("bindal.master_sheet")

REMARK = "REMARK"
STATUS = "STATUS"          # ACTIVE / INACTIVE / PERMANENT INACTIVE (status_sheet.py)
SIZE = "SIZE"              # the style's sizes, XS,S,M,L,XL (status_sheet.py, owner 12 Dec 2026)
UNMAPPED = "UNMAPPED"
INACTIVE = "INACTIVE"
UNMANAGED = "UNMANAGED"
OFF = {"INACTIVE", "DEACTIVE", "NO", "BLOCKED", "ARCHIVED", "READY FOR ACTIVATION"}       # the portal files' Status of a listing that is not live (NO: Snapdeal)
# the owner's names for the tool's two FINAL columns (24 Nov 2026), and its supporting files
SHEET_NAME = {"FINAL SKU": "MASTER SKU", "FINAL MY SKU": "MASTER STYLE CODE"}
TOOL_NAME = {v: k for k, v in SHEET_NAME.items()}
# (28 Nov 2026 the owner renamed the MASTER SKU sheet's columns: NEW STYLE / NEW SKU / MASTER STYLE; both sets are read)
SUPPORTING = {"MASTER SKU": ("Final Sku Sheet.xlsx", {"MASTER SKU": "FINAL SIZE SKU", "MASTER STYLE CODE": "FINAL MY SKU",
                                                      "NEW SKU": "SIZE SKU", "NEW STYLE": "MY SKU",
                                                      "MASTER STYLE": "FINAL MY SKU"}),
              "FABRIC CODE": ("Fabric Code.xlsx", {}),
              "LAUNCH DATE & SIZE COUNT": ("Launch Dates.xlsx", {})}
# COST and STATUS stand after DESIGN-NO (owner, 3 Dec 2026), SIZE after STATUS, in a sheet that has no order of its own yet
AFTER_DESIGN = (cost_sheet.COST, STATUS, SIZE)
OWN_SHEETS = ("MASTER SKU", "FABRIC CODE", "LAUNCH DATE & SIZE COUNT")
MADE = (ms.SHEET, ms.OLD_SHEET, "PORTAL COMBINED", ms.REMOVED, ms.UNMAPPED, ms.NEED)


def master_rows(path: Path) -> list[list]:
    """MASTER DATA (or the tool's own sheet Master) as the tool's read_master gives it: rows in MASTER_COLUMNS
    order, read by header, values as openpyxl had them."""
    wb = load_workbook(path)
    name = ms.sheet_of(wb.sheetnames, ms.SHEET) or ms.sheet_of(wb.sheetnames, ms.OLD_SHEET)
    if name is None:
        raise RuntimeError(f"{path.name} has no {ms.SHEET} sheet (sheets: {', '.join(wb.sheetnames)})")
    rows = wb[name].iter_rows(values_only=True)
    headers = [TOOL_NAME.get(L.text(v), L.text(v)) for v in next(rows, ())]
    # in any order: the owner arranges the columns and write() keeps the order
    missing, twice = [c for c in L.BASE_COLUMNS if c not in headers], [c for c in L.MASTER_COLUMNS if headers.count(c) > 1]
    if missing or twice:
        raise RuntimeError(f"Unexpected {name} columns: missing {missing}, twice {twice} in {headers}")
    target = {n: i for i, n in enumerate(L.MASTER_COLUMNS)}
    moves = [(s, target[n]) for s, n in enumerate(headers) if n in target]
    data = []
    for values in rows:
        row = [None] * len(L.MASTER_COLUMNS)
        for s, d in moves:
            if s < len(values):
                row[d] = values[s]
        data.append(row)
    wb.close()
    return data


def default_columns() -> list[str]:
    names = [SHEET_NAME.get(c, c) for c in L.MASTER_COLUMNS]
    at = names.index("DESIGN-NO") + 1
    names = [*names[:at], *AFTER_DESIGN, *names[at:], REMARK]
    names.insert(names.index(L.PORTAL_DATE_COLUMN) + 1, first_inward.COLUMN)      # owner, 31 Dec 2026
    return names


def column_order(path: Path) -> tuple[list[str], list[str]]:
    """(MASTER DATA's columns in the order the owner has them in the sheet, the columns there that the run does not know).
    One the sheet does not have comes after the column it follows by default."""
    from python_calamine import CalamineWorkbook
    with CalamineWorkbook.from_path(str(path)) as wb:
        name = ms.sheet_of(wb.sheet_names, ms.SHEET)
        first = next(iter(wb.get_sheet_by_name(name).to_python(skip_empty_area=False, nrows=1)), []) if name else []
    known = default_columns()
    heads = [SHEET_NAME.get(L.text(v), L.text(v)) for v in first]
    order = [h for h in dict.fromkeys(heads) if h in known]
    for i, c in enumerate(known):
        if c not in order:
            order.insert(order.index(known[i - 1]) + 1 if i else 0, c)
    return order, [h for h in heads if h and h not in known]


def own_sheets(path: Path) -> list[tuple[str, list, list, list]]:
    """The owner's sheets of the workbook (every sheet the run does not make), cell for cell: (NAME IN CAPITALS,
    headers, rows, merged ranges)."""
    from python_calamine import CalamineWorkbook
    out = []
    with CalamineWorkbook.from_path(str(path)) as wb:
        for name in wb.sheet_names:
            if any(ms.sheet_of([name], m) for m in MADE):
                continue
            sheet = wb.get_sheet_by_name(name)
            raw = sheet.to_python(skip_empty_area=False)
            while raw and all(v in ("", None) for v in raw[-1]):
                raw.pop()
            headers = [("" if v is None else v) for v in raw[0]] if raw else []
            out.append((name.upper(), headers, raw[1:], list(sheet.merged_cell_ranges or [])))
    return out


def supporting_files(sheets, folder: Path, notes: list[str]) -> None:
    """The owner's MASTER SKU / FABRIC CODE / LAUNCH DATE sheets as the tool's supporting/ files (merges kept: a
    fabric code merged over a SKU group counts for every row)."""
    have = {name: (headers, rows, merges) for name, headers, rows, merges in sheets}
    for name, (file, rename) in SUPPORTING.items():
        if name not in have:
            notes.append(f"{ms.FILE} has no {name} sheet: the tool leaves those values as they are")
            continue
        headers, rows, merges = have[name]
        write_sheets(folder / file, [("Sheet1", [rename.get(str(h).strip().upper(), h) for h in headers], rows)],
                     merges={"Sheet1": merges})


def portal_inputs(folder: Path, notes: list[str], portal) -> list[str]:
    """The files in PORTAL SHEET (the Drive folder), into the tool's input/ folder; their names. An owner's file that a
    fresh one saved there replaces is not read."""
    names = []
    children = portal.children()
    for name, meta in sorted(children.items()):
        if portal_files.superseded(name, children):
            continue
        if Path(name).suffix.lower() not in L.SUPPORTED_PORTAL_SUFFIXES | {".zip"}:
            continue
        try:
            got = portal.cached(name, folder, meta)
            if got and got.name != portal_files.input_name(name):
                shutil.move(got, folder / portal_files.input_name(name))
            names.append(name)
        except Exception as exc:  # noqa: BLE001 - the other files still count
            notes.append(f"PORTAL SHEET {name} not read: {str(exc)[:80]}")
    return names


def disabled_channels(channels: list[dict]) -> set[str]:
    """The tool's names of the channels Disabled in OMSGuru (a name also on a channel not Disabled is not one)."""
    if not channels:
        raise RuntimeError("OMSGuru's channel list came back empty (nothing written)")
    off = {L.channel_label(c["channel"]) for c in channels if c["status"].upper() == "DISABLED"}
    return off - {L.channel_label(c["channel"]) for c in channels if c["status"].upper() != "DISABLED"}


def unmanaged_rows(listings: list[dict]) -> list[tuple]:
    """OMSGuru's UnManaged listings linked to a SKU (mapped, though its export leaves them out), as the tool's oms rows."""
    return [(0, x["listing_sku"], x["listing"], L.CHANNEL_ENTITY_PREFIX.sub("", x["channel"]), x["sku"])
            for x in listings if x["sku"]]


def omsguru_export(folder: Path) -> tuple[set[str], list[tuple]]:
    """OMSGuru's channel listing mapping export (every managed listing, every channel), pulled fresh into the folder;
    gives the channels Disabled in OMSGuru and its UnManaged listings (unmanaged_rows)."""
    client = clients.omsguru()
    disabled = disabled_channels(client.channels(every=True))
    warehouses = list(client.warehouses())     # the export form shows only once a warehouse is chosen
    if warehouses:
        client.set_warehouse(warehouses[0])
    data = client.export_listings(wait_minutes=num("LISTING_EXPORT_WAIT_MINUTES", 15))
    if not data:
        raise RuntimeError("OMSGuru's channel listing export came back empty (nothing written)")
    path = folder / ("OMSGURU-MAPPING.zip" if data[:2] == b"PK" else "omsguru-channel_listing_mapping.csv")
    path.write_bytes(data)
    return disabled, unmanaged_rows(client.unmanaged_listings())


# Brand prefixes the tool does not know, each approved by the owner (3 Dec 2026; COR of Myntra EXIM and MURC, a MURCC
# typed short, 31 Dec 2026). One found by new_prefixes() is added
# here only after the owner says so.
APPROVED_PREFIXES = {"FYR1", "MUR2", "FSH2", "COR", "MURC"}
L.PREFIXES.update(APPROVED_PREFIXES)


def drop_approved_prefixes(rows: list[list]) -> int:
    """The SKUs saved with an approved prefix, without it: FYR1-TOP-FK-A33-M -> TOP-FK-A33-M; how many rows. Before the
    tool's steps, as it keeps a saved MASTER SKU and learns from it. The MASTER SKU sheet is applied after."""
    columns = [L.MASTER_COLUMNS.index(n) for n in L.SIZED_SKU_COLUMNS + L.FAMILY_SKU_COLUMNS]
    changed = 0
    for row in rows:
        hit = False
        for at in columns:
            first, _, rest = L.text(row[at]).partition("-")
            if first.upper() in APPROVED_PREFIXES and rest and not rest.split("-")[0].isdigit():
                row[at], hit = rest, True
        changed += hit
    return changed


def fill_from_omsguru(rows: list[list]) -> int:
    """The SKU columns of a row whose seller SKU gives none (Cocoblu's are ASINs), from the SKU OMSGuru has it mapped to
    (owner, 3 Dec 2026), when that is a sized SKU of a style in use (OUT OF STOCK, OOS NEW are not); how many rows. The
    MASTER SKU sheet is applied after."""
    my, size, final, final_my, product = (L.MASTER_COLUMNS.index(n) for n in (
        "MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU", "Product SkuCode (Reference Only)"))
    used = {L.text(row[i]) for row in rows for i in (my, final_my)}
    filled = 0
    for row in rows:
        if any(L.text(row[i]) for i in (my, size, final, final_my)):
            continue
        parsed = L.parse_and_clean(row[product])
        if parsed and parsed.my_sku in used:
            row[my] = row[final_my] = parsed.my_sku
            row[size] = row[final] = parsed.normalized
            filled += 1
    return filled


# Seller SKUs of one style written differently, approved by the owner (3 Dec 2026): MY SKU -> its style
SAME_STYLE = {"BT-2-LACE": "BT-2", "A-COORD-PA-1": "COORD-PA-1", "DRESS-WH-B": "DRESS-WH-B3", "LF-1": "FS-1",
              "AY-SS25-W-SH-SW5703-03B": "TOP-BA-A58", "AY-SS25-W-TO-5804-02-01B": "SHIRT-AA-A59",     # a supplier's codes
              "SS24-W-TO-TQ4289-A": "TOP-BB-A57"}
# One style in two spellings, the right one named by the owner (31 Dec 2026): the wrong one -> the right one
RESPELLED = {"COORD-R-1-N5": "COORD-R1-N5"}
SAME_STYLE.update(RESPELLED)
# Styles not sold on Myntra: their PORTAL LISTING DATE is the LAUNCH DATE until Myntra has one (owner, 31 Dec 2026)
LAUNCH_DATED = ("RD-KNT-",)
SIZE_END = re.compile(r"-(?:XS|S|M|L|XL|XXL|[2-9]XL)$")


def plain_style(my_sku: str) -> str:
    """MY SKU without what is not part of a style: NEW, a size (KU-1-XS of KU-1-XS-L), JUMP- for JUMPSUIT-."""
    if my_sku in SAME_STYLE:
        return SAME_STYLE[my_sku]
    return re.sub(r"^JUMP-", "JUMPSUIT-", SIZE_END.sub("", re.sub(r"-?NEW$", "", my_sku)))


def same_style(rows: list[list], finals) -> int:
    """One style, one MY SKU (owner, 3 Dec 2026): BT-NEW-M -> BT-1-M, KU-1-XS-L -> KU-1-L, JUMP-CC-1-N7-L -> JUMPSUIT-CC-1-N7-L in
    MY SKU / SIZE SKU; how many rows. The style is the row's own MASTER STYLE CODE (a NEW one may have another number there),
    else the plain SKU when it is a style in use (then in all four columns). A style the MASTER SKU sheet lists itself is left
    to the sheet, and one with quite another MASTER STYLE CODE as it is, unless SAME_STYLE names it (LF-1 -> FS-1)."""
    my, size, final, final_my = (L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "SIZE SKU", "FINAL SKU", "FINAL MY SKU"))
    used = {L.text(row[i]) for row in rows for i in (my, final_my)}
    changed = 0
    for row in rows:
        old, sized, master = L.text(row[my]), L.text(row[size]), L.text(row[final_my])
        base = plain_style(old)
        if base == old or not sized.startswith(old + "-") or (old.upper() in finals.by_family and old not in SAME_STYLE):
            continue
        if SIZE_END.search(old) and not SIZE_END.search(sized):     # PANT-B-1-S-30: a waist size, not a size twice
            continue
        if master == base or (old.endswith("NEW") and master and not master.endswith("NEW")):
            style = master
        elif master in ("", old) and base in used:
            style = base
        else:
            continue
        row[my], row[size] = style, style + sized[len(old):]
        if master != style:
            row[final_my], row[final] = row[my], row[size]
        changed += 1
    return changed


def keep_respelled(table: dict) -> None:
    """What the Google Sheet has under a style's wrong spelling counts for the right one, unless that is there itself."""
    for wrong, right in RESPELLED.items():
        if wrong in table:
            table.setdefault(right, table[wrong])


def launch_dated(rows: list[list]) -> int:
    """PORTAL LISTING DATE of the LAUNCH_DATED styles Myntra does not have: their LAUNCH DATE; how many rows. The tool writes
    Myntra's own date over it once the style is listed there."""
    style, launch, listed = (L.MASTER_COLUMNS.index(n) for n in ("FINAL MY SKU", "LAUNCH DATE", L.PORTAL_DATE_COLUMN))
    filled = 0
    for row in rows:
        if row[listed] in (None, "") and row[launch] not in (None, "") and L.text(row[style]).upper().startswith(LAUNCH_DATED):
            row[listed] = row[launch]
            filled += 1
    return filled


def launch_inward(rows: list[list], dates: dict) -> dict:
    """MASTER STYLE CODE -> its (earliest) LAUNCH DATE, for the styles OMSGuru never had stock of (owner, 1 Jan 2027). Worked out
    anew every run and never saved with the stock dates, so the first real stock takes its place."""
    style, launch = (L.MASTER_COLUMNS.index(n) for n in ("FINAL MY SKU", "LAUNCH DATE"))
    found: dict = {}
    for row in rows:
        code, day = L.text(row[style]).upper(), real_date(row[launch])
        if code and code not in dates and isinstance(day, date):
            day = day.date() if isinstance(day, datetime) else day
            found[code] = min(day, found.get(code, day))
    return found


def new_prefixes(rows: list[list]) -> dict[str, tuple[int, str]]:
    """What looks like a brand prefix the code does not know: {prefix: (rows, a seller SKU)}, for the owner to approve. A
    first part of MY SKU that always starts the seller SKU too (a garment word such as DRESS also comes after FSH-), and
    without which at least half of its SKUs, two or more, are SKUs in use. Or, one SKU being enough, a first part that
    OMSGuru's own SKU of the listing does not have (COR-TOP-GI-BVN-11-L mapped to TOP-GI-BVN-11-L): a new style is in
    use nowhere else yet."""
    my, size, product = (L.MASTER_COLUMNS.index(n) for n in ("MY SKU", "SIZE SKU", "Product SkuCode (Reference Only)"))
    without = set()     # MY SKUs OMSGuru has without their first part
    families: dict[str, list] = defaultdict(list)
    for row in rows:
        if L.text(row[my]):
            families[L.text(row[my]).upper()].append(L.text(row[0]))
            rest = L.text(row[size]).upper().partition("-")[2]
            if rest and rest == L.normalize_text(row[product]):
                without.add(L.text(row[my]).upper())
    found = defaultdict(list)
    for sku in families:
        first, _, rest = sku.partition("-")
        if rest and first not in L.PREFIXES | L.CONDITIONAL_PREFIXES:
            found[first].append((sku, rest in families and any(c.isalpha() for c in rest)))
    out = {}
    for first, skus in found.items():
        sellers = [s for sku, _ in skus for s in families[sku]]
        used = sum(known for _, known in skus)
        in_oms = sum(sku in without for sku, _ in skus)
        shown = used >= 2 and used * 2 >= len(skus) or in_oms and in_oms * 2 >= len(skus)
        if shown and all(L.normalize_text(s).startswith(first + "-") for s in sellers):
            out[first] = (len(sellers), sellers[0])
    return out


def same_design(rows: list[list]) -> tuple[int, list[str]]:
    """Every size and listing of a MASTER STYLE CODE carries the style's DESIGN-NO (owner, 12 Dec 2026: a code on one size and
    not the others is wrong). A blank takes the one code its style's rows have; a style with two codes is left as it is and
    named. (rows filled, styles with two codes)"""
    style, design = L.MASTER_COLUMNS.index("FINAL MY SKU"), L.MASTER_COLUMNS.index("DESIGN-NO")
    codes: dict[str, set[str]] = defaultdict(set)
    for r in rows:
        if L.text(r[style]) and L.text(r[design]):
            codes[L.text(r[style]).upper()].add(L.text(r[design]))
    filled = 0
    for r in rows:
        found = codes.get(L.text(r[style]).upper(), set())
        if not L.text(r[design]) and len(found) == 1:
            r[design] = next(iter(found))
            filled += 1
    return filled, sorted(k for k, v in codes.items() if len(v) > 1)


def update(existing: list[list], inputs: Path, supporting: Path, disabled=frozenset(), unmanaged=()) -> dict:
    """The tool's run (update_master.main), step for step, plus the owner's rules: parked rows (in OMSGuru, no sized
    SKU) join MASTER DATA, no new row of a disabled channel, REMARK (remarks_of). {rows, remarks, combined, counts}."""
    log.info("SKUs saved with an approved brand prefix, cleaned: %d rows", drop_approved_prefixes(existing))
    finals = L.FinalSkus(supporting / "Final Sku Sheet.xlsx")
    mapped, oms_rows = L.resolve_listings(inputs)
    new_rows, parked = L.build_master_rows(mapped, existing, finals)
    found = len(new_rows) + len(parked)
    new_rows, parked = ([r for r in part if L.channel_label(r[2]) not in disabled] for part in (new_rows, parked))
    skipped = found - len(new_rows) - len(parked)
    colors = L.ColorIndex(inputs)
    L.refresh_mapped_columns(existing, mapped)
    width = len(L.MASTER_COLUMNS)
    rows = existing + new_rows + [list(r) + [None] * (width - len(r)) for r in parked]
    L.sync_product_reference(rows, oms_rows)
    from_oms = fill_from_omsguru(rows)
    L.enforce_sku_rules(rows)
    log.info("MY SKU / SIZE SKU set to the style's own: %d rows", same_style(rows, finals))
    L.apply_final_skus(rows, finals)
    L.apply_supporting_sheets(rows, supporting / "Fabric Code.xlsx", supporting / "Launch Dates.xlsx")
    design_filled, two_designs = same_design(rows)
    log.info("DESIGN-NO given to the style's other rows: %d; styles with two codes: %s", design_filled, two_designs)
    L.fill_derived_columns(rows, inputs, colors)
    log.info("PORTAL LISTING DATE from LAUNCH DATE (not on Myntra): %d rows", launch_dated(rows))
    ajio_brands = portal_files.set_ajio_brands(rows, portal_files.ajio_brands(inputs))
    combined, _ = L.combined_portal_rows(inputs, colors)
    remarks = remarks_of(rows, oms_rows, combined, disabled, unmanaged)
    lid = L.MASTER_COLUMNS.index("Channel Listing Id")
    for row in rows:
        row[lid] = L.listing_id_value(row[lid])
    counts = {"listings": len(rows), "existing": len(existing), "new": len(new_rows), "parked": len(parked),
              "unmapped": remarks.count(UNMAPPED), "unmanaged": remarks.count(UNMANAGED), "inactive": remarks.count(INACTIVE), "skipped": skipped, "ajio_brands": ajio_brands,
              "prefixes": new_prefixes(rows), "from_oms": from_oms,
              "design_filled": design_filled, "two_designs": two_designs,
              "oms": len(oms_rows), "combined": len(combined)}
    return {"rows": rows, "remarks": remarks, "combined": combined, "counts": counts}


def _portal(channel) -> str:
    """The portal of a channel: MYNTRA PPMP -> MYNTRA, AMAZON FLEX -> AMAZON."""
    return (L.channel_label(channel).split() or [""])[0]


def remarks_of(rows: list[list], oms_rows, combined=(), disabled=frozenset(), unmanaged=()) -> list[str]:
    """REMARK per row. Blank: OMSGuru's export carries the listing, found as the tool finds a row in it
    (sync_product_reference): Channel Name + Channel Listing Id, else Channel Name + Channel Listing SKU Code; or it
    carries the same listing id under another channel of that portal that is not disabled. UNMANAGED: found the same way
    on OMSGuru's UnManaged tab (owner, 3 Dec 2026). Else INACTIVE when the portal's files have the listing only as not
    live, or none has it and its OMSGuru SKU says DELIST. Else UNMAPPED."""
    def index(listings):
        ids, codes, elsewhere = set(), set(), set()
        for _row, channel_sku, listing_id, channel, _product in listings:
            label = L.channel_label(channel)
            ids.add(L.row_key(label, listing_id))
            if L.text(channel_sku):
                codes.add((label, L.text(channel_sku).upper()))
            if L.text(listing_id) and label not in disabled:
                elsewhere.add((_portal(label), L.text(listing_id)))
        return ids, codes, elsewhere

    def has(found, row) -> bool:
        ids, codes, elsewhere = found
        key = L.row_key(row[2], row[1])
        return bool(key in ids or (L.text(row[0]) and (key[0], L.text(row[0]).upper()) in codes)
                    or (_portal(row[2]), key[1]) in elsewhere)

    managed, not_managed = index(oms_rows), index(unmanaged)
    portal, lid, status = (L.COMBINED_COLUMNS.index(c) for c in ("Portal", "Listing / SKU ID", "Status"))
    states = defaultdict(set)
    for r in combined:
        states[(_portal(r[portal]), L.text(r[lid]))].add(L.text(r[status]).upper())
    product = L.MASTER_COLUMNS.index("Product SkuCode (Reference Only)")
    out = []
    for row in rows:
        if has(managed, row):
            out.append("")
        elif has(not_managed, row):
            out.append(UNMANAGED)
        else:
            seen = states.get((_portal(row[2]), L.text(row[1])))
            off = seen <= OFF if seen else L.text(row[product]).upper().startswith("DELIST")
            out.append(INACTIVE if off else UNMAPPED)
    return out


ISO_DAY = re.compile(r"\d{4}-\d\d-\d\d")


def real_date(value):
    """A day kept as text (2026-07-01, the LAUNCH DATE & SIZE COUNT sheet) as a date; anything else as it is."""
    if isinstance(value, str) and ISO_DAY.fullmatch(value.strip()):
        try:
            return datetime.strptime(value.strip(), "%Y-%m-%d")
        except ValueError:
            return value
    return value


def write(path: Path, result: dict, sheets, order=None) -> None:
    """MASTER DATA (the tool's columns under the owner's names, COST, STATUS, SIZE, REMARK) in the owner's column order, the
    owner's sheets. Every date a date shown dd-mm-yyyy, every number a number (owner, 1 Jan 2027)."""
    headers = list(order or default_columns())
    made = [SHEET_NAME.get(c, c) for c in L.MASTER_COLUMNS] + [cost_sheet.COST, REMARK, STATUS, SIZE, first_inward.COLUMN]
    if sorted(headers) != sorted(made):
        raise ValueError(f"MASTER DATA column order is not the run's columns: {headers}")
    at = [made.index(h) for h in headers]
    sizes, inward = (result.get(k) or [None] * len(result["rows"]) for k in ("sizes", "inward"))
    data = ([full[i] for i in at] for full in ([*row, cost, remark or None, status or None, size or None, day]
                                               for row, cost, remark, status, size, day in
            zip(result["rows"], result["costs"], result["remarks"], result["statuses"], sizes, inward, strict=True)))
    out = [(ms.SHEET, headers, data)]          # no PORTAL COMBINED any more (owner, 3 Dec 2026)
    out += [(name, h, [[real_date(v) for v in row] for row in rows]) for name, h, rows, _ in sheets]
    write_sheets(path, out, header_format=ACCENT2_HEADER, freeze=True, autofilter=True, numbers=True,
                 date_format="dd-mm-yyyy", datetime_format="dd-mm-yyyy",
                 column_widths=[(0, len(headers) - 1, 20)], merges={name: m for name, _, _, m in sheets if m})


def run(args) -> int:
    from ..core.drive import DriveFile, agent_folder
    work = Path(tempfile.mkdtemp(prefix="master_sheet_"))
    inputs, supporting = work / "input", work / "supporting"
    inputs.mkdir()
    supporting.mkdir()
    notes: list[str] = []
    target = None
    if args.file:
        src = Path(args.file)
    elif args.no_upload:
        src = ms.download(work / "drive")
    else:
        folder = agent_folder(ms.FOLDER)
        target = DriveFile(folder.children()[ms.FILE]["id"], folder.http)
        src = target.download(work / "drive" / ms.FILE, need_edit=True)
    base = Path(args.base) if args.base else src
    existing = master_rows(base)
    order, unknown = column_order(src)
    if unknown:
        notes.append(f"MASTER DATA columns the run does not know, not kept: {', '.join(unknown)}")
    sheets = own_sheets(Path(args.sheets) if args.sheets else src)
    size = {name: len(rows) for name, _, rows, _ in sheets}
    google = status_sheet.read(work, agent_folder(ms.FOLDER), notes, save=target is not None,
                               known=(size.get(status_sheet.FABRIC, 0), 0, size.get(status_sheet.MASTER, 0)))
    sheets, own_codes = status_sheet.fabric_sheet(status_sheet.master_sku_sheet(sheets, google.similar), google.fabric)
    supporting_files(sheets, supporting, notes)
    costs = cost_sheet.read(work, src, notes)
    log.info("%s: %d MASTER DATA rows (from %s), owner's sheets %s", ms.FILE, len(existing), base.name,
             [s[0] for s in sheets])

    files: list[str] = []
    disabled: set[str] = set()
    unmanaged: list[tuple] = []
    fresh: list[str] = []
    if args.inputs:
        for f in Path(args.inputs).iterdir():
            if f.is_file():
                shutil.copy2(f, inputs / f.name)
    else:
        portal = agent_folder(ms.FOLDER, ms.PORTAL_FOLDER, create=True)
        files = portal_inputs(inputs, notes, portal)
        fresh = portal_files.refresh(inputs, notes, portal if target is not None else None)
        disabled, unmanaged = omsguru_export(inputs)
        log.info("Channels disabled in OMSGuru (no new rows): %s", sorted(disabled))
    result = update(existing, inputs, supporting, disabled, unmanaged)
    for table in (google.status, google.size):
        keep_respelled(table)
    result["statuses"] = status_sheet.statuses_of(result["rows"], google.status)
    result["costs"] = cost_sheet.costs_of(result["rows"], costs)
    result["sizes"], size_from = status_sheet.sizes_of(result["rows"], google.size, sheets)
    inward = first_inward.read(work, agent_folder(ms.FOLDER), result["rows"], src, notes, target is not None, plain_style)
    launched = launch_inward(result["rows"], inward)
    result["inward"] = first_inward.dates_of(result["rows"], inward | launched)
    counts = result["counts"]
    counts["inward_launch"] = len(launched)
    counts["inward"] = sum(d is not None for d in result["inward"])
    style = L.MASTER_COLUMNS.index("FINAL MY SKU")
    no_cost = {L.text(row[style]) for row, cost, status in zip(result["rows"], result["costs"], result["statuses"], strict=True)
               if cost is None and status == "ACTIVE"}
    counts.update(costed=sum(c is not None for c in result["costs"]), no_cost=sorted(no_cost - {""}))
    counts.update(status=Counter(result["statuses"]), fabric=len(google.fabric), own_codes=own_codes,
                  similar=len(google.similar[1]), size_from=size_from)
    # a short export would mark most of the sheet UNMAPPED: OMSGuru's listings against the sheet's rows
    if counts["oms"] < num("MASTER_SHEET_MIN_SHARE", 0.7) * max(len(existing), 1):
        raise RuntimeError(f"OMSGuru gave {counts['oms']:,} listings, the sheet has {len(existing):,}: too few to "
                           "update on (nothing written)")
    if counts["listings"] >= 1_048_576:
        raise ValueError("MASTER DATA exceeds the Excel worksheet size limit")
    log.info("MasterSheet: %s", counts)

    out = work / ms.FILE
    write(out, result, sheets, order)
    from python_calamine import CalamineWorkbook
    with CalamineWorkbook.from_path(str(out)) as wb:
        if wb.get_sheet_by_name(ms.SHEET).height != counts["listings"] + 1:
            raise ValueError("Written MASTER DATA rows differ from the updated listings")
    shutil.copy2(out, output_dir("master_sheet") / ms.FILE)
    if target is not None:
        target.upload(out)
    text = message(counts, files, notes, datetime.now(), fresh)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
    return 0


def message(c: dict, files: list[str], notes: list[str], now: datetime, fresh=()) -> str:
    lines = [f"🗂 MasterSheet updated (OMSGuru mapping tool) · {now:%d %b %Y %I:%M %p}",
             f"MASTER DATA: {c['listings']:,} listings ({c['new'] + c['parked']:,} new, "
             f"{c['parked']:,} of them without a sized SKU)",
             f"OMSGuru export: {c['oms']:,} listings",
             f"Marked UNMAPPED (to be mapped in OMSGuru): {c['unmapped']:,}",
             f"Marked UNMANAGED (on OMSGuru's UnManaged tab): {c['unmanaged']:,}",
             f"Marked INACTIVE (not in OMSGuru, off on the portal): {c['inactive']:,}",
             f"Not added (channel disabled in OMSGuru): {c['skipped']:,}",
             *([f"SKUs filled from OMSGuru (the seller SKU gives none): {c['from_oms']:,}"] if c["from_oms"] else []),
             f"AJIO brands set from the brand files: {c['ajio_brands']:,}",
             *(f"❓ New SKU prefix? {p}- ({n:,} rows, e.g. {sku}). Not removed until you approve it"
               for p, (n, sku) in c["prefixes"].items()),
             "STATUS: " + ", ".join(f"{s} {c['status'][s]:,}" for s in status_sheet.STATUSES)
             + f", in no tab {c['status']['']:,}",
             *([f"SIZE: from the Google Sheet's {status_sheet.SIZES} tab {c['size_from'][status_sheet.SIZES]:,}, from "
                f"{status_sheet.LAUNCH} {c['size_from'][status_sheet.LAUNCH]:,}, blank {c['size_from']['']:,}"]
              if "size_from" in c else []),
             f"MASTER SKU rows from the Google Sheet (SIMILER): {c['similar']:,}",
             *([f"DESIGN-NO given to the other sizes of its style: {c['design_filled']:,}"] if c.get("design_filled") else []),
             *([f"⚠️ Styles with two DESIGN-NOs (left as they are): {', '.join(c['two_designs'][:10])}"
                + (" ..." if len(c["two_designs"]) > 10 else "")] if c.get("two_designs") else []),
             f"Fabric codes from the Google Sheet: {c['fabric']:,}"
             + (f" (+{c['own_codes']} only in {ms.FILE}, kept)" if c["own_codes"] else ""),
             f"COST filled: {c['costed']:,} listings"
             + (f"; ACTIVE styles without a cost: {len(c['no_cost'])} ({', '.join(c['no_cost'][:10])}"
                + (" ..." if len(c["no_cost"]) > 10 else "") + ")" if c["no_cost"] else ""),
             f"{first_inward.COLUMN} filled: {c['inward']:,} listings"
             + (f"; no stock in OMSGuru yet, LAUNCH DATE shown: {c['inward_launch']} styles" if c.get("inward_launch") else ""),
             f"PORTAL SHEET files: {len(files)}",
             f"Fresh from the portals: {', '.join(fresh) or 'none'}"]
    lines += notes
    lines.append(f"📁 Drive: AGENT WORK / {ms.FOLDER} / {ms.FILE}")
    return "\n".join(lines)


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="run.py master-sheet", description="MASTER DATA from the OMSGuru mapping tool")
    p.add_argument("--no-upload", action="store_true", help="build it, do not save it on Drive")
    p.add_argument("--no-telegram", action="store_true", help="print the report instead of sending it")
    p.add_argument("--file", help="a local MasterSheet.xlsx to build on (nothing saved on Drive)")
    p.add_argument("--base", help="take MASTER DATA from this workbook (its MASTER DATA or Master sheet) instead")
    p.add_argument("--sheets", help="take the owner's sheets (MASTER SKU, FABRIC CODE ...) from this workbook instead")
    p.add_argument("--inputs", help="a local input/ folder (portal files + OMSGuru export) instead of Drive + OMSGuru")
    return run_bot("MasterSheet", p, run, argv)
