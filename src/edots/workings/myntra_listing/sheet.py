"""A filled Myntra listing sheet, checked before it is sent: what Myntra refused in December 2026 for reasons seen in the file."""
from __future__ import annotations

import io
from collections import Counter
from dataclasses import dataclass, field

from python_calamine import CalamineWorkbook

NOT_DATA = {"__instructions", "masterdata"}


@dataclass
class Sheet:
    article: str = ""
    brand: str = ""
    styles: int = 0
    skus: int = 0
    problems: list[str] = field(default_factory=list)


def _text(v) -> str:
    return str(int(v)) if isinstance(v, float) and v.is_integer() else str(v if v is not None else "").strip()


def _known(value: str, names: set[str]) -> str:
    return next((n for n in names if n.casefold() == value.casefold()), "")


def check(data: bytes, articles: set[str], brands: set[str]) -> Sheet:
    """The template's one data sheet is named after its article type; its headings are the row with vendorSkuCode."""
    out = Sheet()
    try:
        book = CalamineWorkbook.from_filelike(io.BytesIO(data))
    except Exception as exc:  # noqa: BLE001 - whatever is wrong with the file, it is named and not sent
        out.problems.append(f"not a readable Excel file ({exc})")
        return out
    names = [n for n in book.sheet_names if n.strip().casefold() not in NOT_DATA]
    if len(names) != 1:
        out.problems.append(f"{len(names)} data sheets, Myntra's template has one")
        return out
    out.article = _known(names[0].strip(), articles)
    if not out.article:
        out.problems.append(f"sheet '{names[0]}' is no article type of Myntra")
    rows = [[_text(c) for c in r] for r in book.get_sheet_by_name(names[0]).to_python(skip_empty_area=False)]
    at = next((i for i, r in enumerate(rows[:10]) if "vendorSkuCode" in r), None)
    if at is None or "styleGroupId" not in rows[at] or "brand" not in [h.casefold() for h in rows[at]]:
        out.problems.append("the headings vendorSkuCode, styleGroupId and brand were not found: is it Myntra's template?")
        return out
    head = rows[at]
    sku, group, brand = head.index("vendorSkuCode"), head.index("styleGroupId"), [h.casefold() for h in head].index("brand")
    lines = [r for r in rows[at + 1:] if r[sku] or r[group]]
    if not lines:
        out.problems.append("no style in it")
        return out
    out.skus, out.styles = len(lines), len({r[group] for r in lines if r[group]})
    if n := sum(not r[group] for r in lines):
        out.problems.append(f"styleGroupId is empty in {n} rows")
    if n := sum(not r[sku] for r in lines):
        out.problems.append(f"vendorSkuCode is empty in {n} rows")
    twice = [s for s, n in Counter(r[sku].upper() for r in lines if r[sku]).items() if n > 1]
    if twice:
        out.problems.append(f"the same SKU twice: {', '.join(twice[:5])}")
    found = sorted({r[brand] for r in lines})
    if len(found) != 1 or not found[0]:
        out.problems.append(f"one brand a sheet, this one has: {', '.join(b or 'empty' for b in found)}")
    elif not _known(found[0], brands):
        out.problems.append(f"brand {found[0]} is not one of this account's")
    else:
        out.brand = _known(found[0], brands)
    return out
