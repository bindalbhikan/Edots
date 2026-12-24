"""The GST workbook: a summary for the accountant in front, then the owner's own sheets as made by hand until now."""
from __future__ import annotations

from collections.abc import Iterable
from datetime import date
from pathlib import Path
from typing import TYPE_CHECKING

from ..core.xlsx import ACCENT2_HEADER, sheet_name
from .lines import FK_VALUE, LINE, MOVE, PORTALS, RETURN, SALE, SEPARATE, SHORT, STATES, TCS, Month, gstin_state

if TYPE_CHECKING:
    import polars as pl

TCS_RATE, TDS_RATE = 0.005, 0.001     # docs/bots/gst.md: the notifications they come from
NONE = "—"
MONEY = ["IGST", "CGST", "SGST"]
SALE_FILL, RETURN_FILL = "#FCD8C4", "#FCC4D0"


def day(d: date | None) -> str:
    return f"{d.day}-{d:%b-%Y}" if d else ""


def of_book(m: Month, separate: str = "") -> "tuple[pl.DataFrame, pl.DataFrame]":
    """(lines, tcs) of the main workbook, or of the separate company's."""
    import polars as pl
    accounts = [a for a, name in SEPARATE.items() if (name == separate if separate else True)]
    mine = pl.col("ACCOUNT").is_in(accounts) if separate else ~pl.col("ACCOUNT").is_in(accounts)
    empty = {c: pl.Utf8 if c in ("PORTAL", "ACCOUNT", "GSTIN", "KIND", "STATE") else pl.Float64 for c in (*LINE, *TCS)}
    lines = pl.concat([x.select(LINE) for x in m.lines]) if m.lines else pl.DataFrame(schema={c: empty[c] for c in LINE})
    tcs = pl.concat([x.select(TCS) for x in m.tcs]) if m.tcs else pl.DataFrame(schema={c: empty[c] for c in TCS})
    lines = lines.filter(mine).with_columns(pl.col("GSTIN").fill_null("").str.strip_chars())
    # AJIO's report names no GSTIN of the seller, only the state: it is the seller's GSTIN there that the other portals name
    own = {g[:2]: g for g in lines["GSTIN"].unique().to_list() if len(g) == 15}
    lines = lines.with_columns(pl.when(pl.col("GSTIN").str.len_chars() == 2).then(pl.col("GSTIN").replace(own)).otherwise(pl.col("GSTIN")).alias("GSTIN"))
    return lines, tcs.filter(mine)


def companies(lines: "pl.DataFrame") -> list[str]:
    """The companies (the PAN inside a GSTIN) of these lines: a workbook must hold one."""
    return sorted({g[2:12] for g in lines["GSTIN"].unique().to_list() if len(g) == 15})


def totals(lines: "pl.DataFrame", by: list[str]) -> list[dict]:
    """Sale, return, net and the net tax of each group."""
    import polars as pl
    sale, back = pl.col("KIND") == SALE, pl.col("KIND") == RETURN
    if not lines.height:
        return []
    return lines.group_by(by).agg(
        pl.col("QTY").filter(sale).sum().alias("SALE QTY"), pl.col("TAXABLE").filter(sale).sum().alias("SALE TAXABLE"),
        pl.col("QTY").filter(back).sum().alias("RETURN QTY"), pl.col("TAXABLE").filter(back).sum().alias("RETURN TAXABLE"),
        *((pl.col(c).filter(sale).sum() - pl.col(c).filter(back).sum()).alias(c) for c in MONEY)).with_columns(
        (pl.col("SALE QTY") - pl.col("RETURN QTY")).alias("NET QTY"), (pl.col("SALE TAXABLE") - pl.col("RETURN TAXABLE")).alias("NET TAXABLE"),
        (pl.col("IGST") + pl.col("CGST") + pl.col("SGST")).alias("TOTAL TAX")).sort(by).to_dicts()


FIGURES = ["SALE QTY", "SALE TAXABLE", "RETURN QTY", "RETURN TAXABLE", "NET QTY", "NET TAXABLE", *MONEY, "TOTAL TAX"]


def portal_rows(m: Month, lines: "pl.DataFrame", separate: str = "") -> list[dict]:
    """A row a portal; a portal no file gave has no figures (never 0), one with a part missing says so."""
    found = {r["PORTAL"]: r for r in totals(lines, ["PORTAL"])}
    out = []
    for portal in ["MYNTRA"] if separate else PORTALS:
        lack = m.missing.get(separate or portal, [])
        row = found.get(portal)
        status = "COMPLETE" if row and not lack else "NOT COMPLETE: " + "; ".join(lack) if row else "NO FILE: " + "; ".join(lack or ["nothing for this month"])
        out.append({"PORTAL": portal, **({k: row[k] for k in FIGURES} if row else dict.fromkeys(FIGURES)), "STATUS": status})
    return out


def tcs_rows(m: Month, lines: "pl.DataFrame", tcs: "pl.DataFrame") -> list[dict]:
    """A row a portal and GSTIN: what the portal says it collected, and 0.5 % of the value it collected it on. A portal whose
    file has no TCS gets the worked-out figure alone."""
    import polars as pl
    net = {(r["PORTAL"], r["GSTIN"]): r["NET TAXABLE"] for r in totals(lines, ["PORTAL", "GSTIN"])}
    sign = pl.when(pl.col("KIND") == SALE).then(1.0).otherwise(-1.0)
    theirs = {(r["PORTAL"], r["GSTIN"]): r for r in tcs.group_by("PORTAL", "GSTIN").agg((pl.col(c) * sign).sum() for c in ("ON", *MONEY)).to_dicts()}
    out = []
    for (portal, gstin), value in sorted(net.items(), key=lambda x: (PORTALS.index(x[0][0]), x[0][1])):
        if portal == "AJIO":              # AJIO buys on the seller's invoice: no supply through an operator, no TCS
            continue
        t = theirs.get((portal, gstin))
        on = t["ON"] if t else value
        total = t["IGST"] + t["CGST"] + t["SGST"] if t else None
        out.append({"PORTAL": portal, "OUR GSTIN": gstin, "STATE": gstin_state(gstin), "NET TAXABLE": value, "TCS ON": on,
                    "TCS IGST": t["IGST"] if t else None, "TCS CGST": t["CGST"] if t else None, "TCS SGST": t["SGST"] if t else None,
                    "TCS BY PORTAL": total, "TCS AT 0.5%": on * TCS_RATE, "DIFFERENCE": total - on * TCS_RATE if t else None})
    return out


def tds_rows(m: Month, lines: "pl.DataFrame", separate: str = "") -> list[dict]:
    net = {(r["PORTAL"], r["ACCOUNT"]): r["NET TAXABLE"] for r in totals(lines, ["PORTAL", "ACCOUNT"])}
    kept = {(t.portal, t.account): t for t in m.tds}
    out = []
    for portal, account in sorted(set(net) | {k for k in kept if (k[1] in SEPARATE) == bool(separate)}, key=lambda k: (PORTALS.index(k[0]), k[1])):
        t, value = kept.get((portal, account)), net.get((portal, account))
        out.append({"PORTAL": portal, "ACCOUNT": account, "NET TAXABLE": value, "TDS BY PORTAL": t.amount if t else None,
                    "TDS AT 0.1%": None if value is None else value * TDS_RATE, "SOURCE": t.source if t else
                    "its payment report of the month is not there" if portal in ("MYNTRA", "AJIO") else "not in the portal's file"})
    return out


def moves(m: Month) -> "pl.DataFrame | None":
    import polars as pl
    found = [t.select(MOVE) for t in m.transfers if t.height]
    return pl.concat(found, how="vertical_relaxed") if found else None


class Book:
    """One workbook, written block by block (a title, a header, rows, a total)."""

    def __init__(self, path: Path):
        import xlsxwriter
        path.parent.mkdir(parents=True, exist_ok=True)
        self.wb = xlsxwriter.Workbook(str(path), {"strings_to_numbers": False, "strings_to_formulas": False, "strings_to_urls": False, "nan_inf_to_errors": True})
        f = self.wb.add_format
        self.head_right, self.dash = f({**ACCENT2_HEADER, "align": "right"}), f({"align": "right"})
        self.head_in, self.text_in = f({**ACCENT2_HEADER, "indent": 1}), f({"indent": 1})
        self.head, self.bold, self.title = f(ACCENT2_HEADER), f({"bold": True}), f({"bold": True, "font_size": 14})
        self.money, self.qty = f({"num_format": "#,##0.00"}), f({"num_format": "#,##0"})
        self.money_total, self.qty_total = f({"num_format": "#,##0.00", "bold": True, "top": 1}), f({"num_format": "#,##0", "bold": True, "top": 1})
        self.text_total, self.wrap = f({"bold": True, "top": 1}), f({"text_wrap": True, "valign": "top"})
        self.fills = {c: f({"bold": True, "bg_color": c}) for c in (SALE_FILL, RETURN_FILL, "#FFF2CC")}
        self.plain = f({})
        self.warn = f({"bold": True, "font_color": "#C00000"})
        self.taken: set[str] = set()

    def sheet(self, name: str) -> "Sheet":
        ws = self.wb.add_worksheet(sheet_name(name, self.taken))
        self.taken.add(ws.get_name())
        return Sheet(self, ws)

    def close(self) -> None:
        self.wb.close()


class Sheet:
    def __init__(self, book: Book, ws):
        self.book, self.ws, self.row, self.widths = book, ws, 0, {}
        ws.set_paper(9)             # A4 across, all columns on one page
        ws.set_landscape()
        ws.fit_to_pages(1, 0)

    def _put(self, c: int, v, money=None, qty=None, text=None) -> None:
        if v is None or v == "":
            if text is not None:
                self.ws.write_blank(self.row, c, None, text)
            return
        if isinstance(v, (int, float)):
            self.ws.write_number(self.row, c, v, qty if isinstance(v, int) else money)
            shown = f"{v:,.2f}"
        else:
            shown = str(v)
            self.ws.write_string(self.row, c, shown, text) if text is not None else self.ws.write_string(self.row, c, shown)
        self.widths[c] = max(self.widths.get(c, 0), len(shown))

    def line(self, text: str, fmt=None) -> None:
        """A line of text over the columns (its length does not widen the first one)."""
        self.ws.write_string(self.row, 0, text, fmt if fmt is not None else self.book.bold)
        self.row += 1

    def header(self, names: Iterable[str], fmt=None, right: int = 99) -> None:
        """right: the column from which the names stand on the right, over their figures."""
        for c, name in enumerate(names):
            self.ws.write_string(self.row, c, name, fmt if fmt is not None else self.book.head_right if c >= right else self.book.head)
            self.widths[c] = max(self.widths.get(c, 0), len(name))
        self.row += 1

    def rows(self, rows: Iterable[Iterable], total: bool = False) -> None:
        b = self.book
        for row in rows:
            for c, v in enumerate(row):
                self._put(c, v, b.money_total if total else b.money, b.qty_total if total else b.qty, b.text_total if total else None)
            self.row += 1

    def table(self, names: list[str], rows: list[dict], total: list[str] | None = None, whole: tuple[str, ...] = ("SALE QTY", "RETURN QTY", "NET QTY", "QTY")) -> None:
        """total: the columns that get a sum. An unknown figure is a dash, and a sum over one leaves it out."""
        def cell(r, n):
            v = r.get(n)
            return NONE if v is None else round(v) if n in whole and isinstance(v, float) and v.is_integer() else v
        # figures and their names stand on the right; the last column is free to run on over the empty cells after it
        figure = {n for n in names if any(isinstance(r.get(n), (int, float)) for r in rows)}
        for c, n in enumerate(names):
            self.ws.write_string(self.row, c, n, self.book.head_right if n in figure else self.book.head_in if c else self.book.head)
            self.widths[c] = max(self.widths.get(c, 0), len(n) + 2)
        self.row += 1
        kept = dict(self.widths)
        for r in rows:
            for c, n in enumerate(names):
                self._put(c, cell(r, n), self.book.money, self.book.qty, self.book.dash if n in figure else self.book.text_in if c else None)
            self.row += 1
        if names[-1] not in figure:
            self.widths[len(names) - 1] = kept.get(len(names) - 1, 0)
        if total:
            sums = {n: sum(r[n] for r in rows if isinstance(r.get(n), (int, float))) for n in total}
            self.rows([["TOTAL" if i == 0 else cell(sums, n) if n in sums else "" for i, n in enumerate(names)]], total=True)
        self.row += 1

    def done(self, freeze: int = 0, most: int = 45) -> None:
        for c, w in self.widths.items():
            self.ws.set_column(c, c, min(w + 2, most))
        if freeze:
            self.ws.freeze_panes(freeze, 0)


def _summary(b: Book, m: Month, title: str, lines, tcs, separate: str) -> None:
    import polars as pl
    s = b.sheet("SUMMARY")
    rows = portal_rows(m, lines, separate)
    s.line(title, b.title)
    bad = [r for r in rows if r["STATUS"] != "COMPLETE"]
    s.line("Every portal's file was there." if not bad else "NOT COMPLETE: " + ", ".join(r["PORTAL"] for r in bad) + " (see STATUS). The totals are without what is missing.",
           b.bold if not bad else b.warn)
    s.row += 1
    s.line("1. PORTAL WISE", b.fills["#FFF2CC"])
    s.table(["PORTAL", *FIGURES, "STATUS"], rows, FIGURES)
    s.line("2. GSTIN WISE (a return is filed for each GSTIN)", b.fills["#FFF2CC"])
    names = ["OUR GSTIN", "STATE", "PORTAL", *[f for f in FIGURES if "QTY" not in f]]
    by_gstin = totals(lines, ["GSTIN", "PORTAL"])
    s.header(names, right=3)
    for gstin in sorted({r["GSTIN"] for r in by_gstin}):
        group = [r for r in by_gstin if r["GSTIN"] == gstin]
        s.rows([gstin if len(gstin) == 15 else NONE, gstin_state(gstin), r["PORTAL"], *(r[n] for n in names[3:])] for r in group)
        s.rows([[gstin if len(gstin) == 15 else NONE, "TOTAL", "", *(sum(r[n] for r in group) for n in names[3:])]], total=True)
    s.row += 1
    moved = None if separate else moves(m)
    if not separate and m.missing.get("SJIT"):
        s.line("STOCK TRANSFERS NOT COMPLETE: " + "; ".join(m.missing["SJIT"]), b.warn)
    if moved is not None:
        s.line("3. STOCK TRANSFERS BETWEEN OUR GSTINs (not in the sale above)", b.fills["#FFF2CC"])
        groups = moved.group_by("PORTAL", "FROM", "TO", "TYPE").agg(pl.col("INVOICE").n_unique().cast(pl.Int64).alias("INVOICES"), pl.col("QTY").sum(),
                                                                  pl.col("TAXABLE", "IGST", "CGST", "SGST").sum()).sort("PORTAL", "FROM", "TO")
        s.table(["FROM GSTIN", "TO GSTIN", "PORTAL", "TYPE", "INVOICES", "QTY", "TAXABLE", *MONEY],
                [{**r, "FROM GSTIN": r["FROM"], "TO GSTIN": r["TO"]} for r in groups.to_dicts()], ["INVOICES", "QTY", "TAXABLE", *MONEY], whole=("QTY",))
    s.done()


def _tax_kept(b: Book, m: Month, lines, tcs, separate: str) -> None:
    s = b.sheet("TCS TDS")
    s.line(f"TCS and TDS the portals keep, {m.month:%B %Y}", b.title)
    s.row += 1
    s.line("1. GST TCS (section 52), to match with the TCS credit received on the GST portal", b.fills["#FFF2CC"])
    s.table(["PORTAL", "OUR GSTIN", "STATE", "NET TAXABLE", "TCS ON", "TCS IGST", "TCS CGST", "TCS SGST", "TCS BY PORTAL", "TCS AT 0.5%", "DIFFERENCE"],
            tcs_rows(m, lines, tcs), ["NET TAXABLE", "TCS ON", "TCS IGST", "TCS CGST", "TCS SGST", "TCS BY PORTAL", "TCS AT 0.5%"])
    s.line("2. INCOME TAX TDS, to match with Form 26AS", b.fills["#FFF2CC"])
    s.table(["PORTAL", "ACCOUNT", "NET TAXABLE", "TDS BY PORTAL", "TDS AT 0.1%", "SOURCE"], tds_rows(m, lines, separate),
            ["NET TAXABLE", "TDS BY PORTAL", "TDS AT 0.1%"])
    for text in ("A dash = the portal's file does not say. The columns AT 0.5% and AT 0.1% are worked out from the rate, not taken from a portal.",
                 "TCS ON is the value the portal worked its TCS on. Myntra's is the customer's price less GST, which holds the GTA fee; the taxable value of its "
                 "sheets is without that fee.",
                 "AJIO has no TCS line: it buys the goods on our invoice, so there is no sale through it.",
                 "Myntra's and AJIO's TDS go by payout or invoice day, so they differ a little from 0.1% of the month's sale."):
        s.line(text, b.plain)
    s.done()


def _notes(b: Book, m: Month, notes: list[str]) -> None:
    s = b.sheet("NOTES")
    s.header(["NOTE"])
    s.ws.set_column(0, 0, 140)
    for n in notes:
        s.ws.write_string(s.row, 0, n, b.wrap)
        s.row += 1


def _by_state(lines, portal: str, gstin: str, kind: str) -> list[dict]:
    import polars as pl
    return lines.filter((pl.col("PORTAL") == portal) & (pl.col("GSTIN") == gstin) & (pl.col("KIND") == kind)).group_by("STATE", "RATE").agg(
        pl.col("QTY", "TAXABLE", *MONEY).sum()).with_columns((pl.col("IGST") + pl.col("CGST") + pl.col("SGST")).alias("TAX")).sort("STATE", "RATE").to_dicts()


def _state_sheets(b: Book, lines, portal: str, prefix: str, names: list[str], back: float, upper: bool, title: bool) -> None:
    """The owner's FL_xx / MYNTRA_xx: a sheet a GSTIN, a SALE block and a RETURN block, a line a state (and rate).
    back: the sign returns have on that sheet, as the owner keeps it."""
    import polars as pl
    for gstin in sorted(lines.filter(pl.col("PORTAL") == portal)["GSTIN"].unique().to_list()):
        s = b.sheet(f"{prefix}_{SHORT.get(gstin[:2], gstin[:2])}")
        if title:
            s.line(gstin)
        for kind, sign, fill in ((SALE, 1.0, SALE_FILL), (RETURN, back, RETURN_FILL)):
            s.line(kind, b.fills[fill])
            s.header(names, b.bold)
            rows = _by_state(lines, portal, gstin, kind)
            s.rows([r["STATE"].upper() if upper else r["STATE"], round(r["QTY"]), r["TAXABLE"] * sign, r["TAX"] * sign, r["RATE"]] for r in rows)
            s.rows([["TOTAL", round(sum(r["QTY"] for r in rows)), sum(r["TAXABLE"] for r in rows) * sign, sum(r["TAX"] for r in rows) * sign, ""]], total=True)
            s.row += 1
        s.done()


def _pivot(b: Book, name: str, lines, portal: str, kind: str, sign: float, upper: bool) -> None:
    """The owner's MEESHO / NYKAA / SNAPDEAL sheets: a rate, its states, the total."""
    import polars as pl
    mine = lines.filter((pl.col("PORTAL") == portal) & (pl.col("KIND") == kind))
    if not mine.height:
        return
    s = b.sheet(name)
    s.header(["STATE", "QTY", "TAXABLE", "IGST", "CGST", "SGST", "TOTAL TAX", "VALUE WITH TAX"])

    def figures(rows: list[dict]) -> list:
        t = [sum(r[c] for r in rows) * sign for c in ("TAXABLE", *MONEY)]
        return [round(sum(r["QTY"] for r in rows)), *t, sum(t[1:]), sum(t)]
    every = [r for g in sorted(mine["GSTIN"].unique().to_list()) for r in _by_state(mine, portal, g, kind)]
    for rate in sorted({r["RATE"] for r in every}):
        group = [r for r in every if r["RATE"] == rate]
        s.rows([[f"GST {rate:g}%", *figures(group)]], total=True)
        s.rows([r["STATE"].upper() if upper else r["STATE"], *figures([r])] for r in group)
    s.rows([["TOTAL", *figures(every)]], total=True)
    s.done(freeze=1)


def _amazon(b: Book, lines) -> None:
    import polars as pl
    mine = lines.filter(pl.col("PORTAL") == "AMAZON")
    if not mine.height:
        return
    s = b.sheet("AZ_B2C")
    s.header(["STATE", "QTY", "TAXABLE", "VALUE WITH TAX", "TOTAL TAX", "GST RATE"])

    def figures(rows: list[dict], sign: float) -> list:
        return [round(sum(r["QTY"] for r in rows)), sum(r["TAXABLE"] for r in rows) * sign, sum(r["TAXABLE"] + r["TAX"] for r in rows) * sign,
                sum(r["TAX"] for r in rows) * sign]
    for gstin in sorted(mine["GSTIN"].unique().to_list()):
        s.line(gstin)
        for kind, name, sign in ((RETURN, "Refund", -1.0), (SALE, "Shipment", 1.0)):
            rows = _by_state(mine, "AMAZON", gstin, kind)
            s.rows([[name, *figures(rows, sign), ""]], total=True)
            s.rows([r["STATE"].upper(), *figures([r], sign), r["RATE"]] for r in rows)
    s.done(freeze=1)


def _flipkart_b2b(b: Book, m: Month) -> None:
    import polars as pl

    from ..core.tables import pnum
    if m.b2b is None or not m.b2b.height:
        return
    cols = ["Business GST Number", "Event Sub Type", "Item Quantity", FK_VALUE, "IGST Rate", "IGST Amount", "CGST Rate", "CGST Amount",
            "SGST Rate (or UTGST as applicable)", "SGST Amount (Or UTGST as applicable)", "Buyer Invoice ID", "Buyer Invoice Date", "Customer's Delivery State", "Business Name"]
    number = set(cols[2:10])
    df = m.b2b.with_columns(pnum(pl.col(c)).fill_null(0.0).alias(c) for c in number).with_columns(
        pl.col("Buyer Invoice Date").str.slice(0, 10), pl.col("Seller GSTIN").str.strip_chars("' "))
    for gstin in sorted(df["Seller GSTIN"].unique().to_list()):
        s = b.sheet(f"FL B2B_{SHORT.get(gstin[:2], gstin[:2])}")
        rows = df.filter(pl.col("Seller GSTIN") == gstin).sort("Business GST Number", "Buyer Invoice Date").select(cols).rows()
        s.line(f"SELLER GSTIN : {gstin}  ({STATES.get(gstin[:2], '')})   These lines are in FL_{SHORT.get(gstin[:2], gstin[:2])} too: do not add them again.")
        s.header(["Business GST Number", "Event Sub Type", "Item Quantity", "Taxable Value", *cols[4:]])
        s.rows(rows)
        s.rows([["TOTAL", "", *(sum(r[i] for r in rows) if "Rate" not in cols[i] else "" for i in range(2, 10)), "", "", "", ""]], total=True)
        s.done(freeze=2)


def _amazon_moves(b: Book, moved) -> None:
    import polars as pl
    az = moved.filter(pl.col("PORTAL") == "AMAZON")
    if az.height:
        s = b.sheet("AZ_STOCK TRANSFER")
        s.header(["Transaction Type", "From GSTIN", "To GSTIN", "From", "To", "Invoice Number", "Invoice Date", "Quantity", "Taxable Value", "Rate", "IGST", "CGST", "SGST", "IRN"])
        s.rows([r["TYPE"], r["FROM"], r["TO"], r["FROM WH"], r["TO WH"], r["INVOICE"], day(r["DATE"]), round(r["QTY"]), r["TAXABLE"], r["RATE"], r["IGST"], r["CGST"],
                r["SGST"], r["IRN"]] for r in az.to_dicts())
        s.done(freeze=1)


def _sjit_moves(b: Book, moved) -> None:
    import polars as pl
    sj = moved.filter(pl.col("PORTAL") != "AMAZON")
    for gstin in sorted(sj["FROM"].unique().to_list()):
        s = b.sheet(f"SJIT_{SHORT.get(gstin[:2], gstin[:2])}")
        s.line(f"SELLER GSTIN : {gstin}  ({STATES.get(gstin[:2], '')})")
        s.header(["Receiver GSTIN", "Type", "Item Quantity", "Taxable Value", "IGST Rate", "IGST Amount", "CGST Amount", "SGST Amount", "Invoice No", "Invoice Date",
                  "Receiver State", "From WH", "To WH", "IRN"])
        rows = sj.filter(pl.col("FROM") == gstin).to_dicts()
        s.rows([r["TO"], r["TYPE"], round(r["QTY"]), r["TAXABLE"], r["RATE"], r["IGST"], r["CGST"], r["SGST"], r["INVOICE"], day(r["DATE"]),
                STATES.get(r["TO"][:2], r["TO"]), r["FROM WH"], r["TO WH"], r["IRN"]] for r in rows)
        s.rows([["TOTAL", "", round(sum(r["QTY"] for r in rows)), sum(r["TAXABLE"] for r in rows), "", sum(r["IGST"] for r in rows), sum(r["CGST"] for r in rows),
                 sum(r["SGST"] for r in rows), *[""] * 6]], total=True)
        s.done(freeze=2)


def _ajio(b: Book, m: Month) -> None:
    for name, df, number, what in (("AJIO_SALE", m.ajio_sale, "Seller Invoice No", "Shipped QTY"), ("AJIO RETURN", m.ajio_return, "Credit Note Number", "Return QTY")):
        if df is None or not df.height:
            continue
        s = b.sheet(name)
        s.header([number, "TAX RATE", what, "TAXABLE", "CGST AMOUNT", "SGST AMOUNT", "IGST AMOUNT", "TOTAL TAX", "VALUE WITH TAX", "DATE"])
        rows = df.to_dicts()

        def figures(r: dict) -> list:
            tax = r["CGST"] + r["SGST"] + r["IGST"]
            return [r["TAXABLE"], r["CGST"], r["SGST"], r["IGST"], tax, r["TAXABLE"] + tax]
        s.rows([r[number], r["RATE"], round(r["QTY"]), *figures(r), day(r["DATE"])] for r in rows)
        s.rows([["TOTAL", "", round(sum(r["QTY"] for r in rows)), *figures({c: sum(r[c] for r in rows) for c in ("TAXABLE", *MONEY)}), ""]], total=True)
        s.done(freeze=1)


def write(path: Path, m: Month, title: str, notes: list[str], separate: str = "") -> Path:
    """The month's workbook; separate: the other company's, which has only its Myntra lines."""
    lines, tcs = of_book(m, separate)
    b = Book(path)
    _summary(b, m, title, lines, tcs, separate)
    _tax_kept(b, m, lines, tcs, separate)
    _notes(b, m, notes)
    moved = None if separate else moves(m)
    if not separate:
        _amazon(b, lines)
        if moved is not None:
            _amazon_moves(b, moved)
        _flipkart_b2b(b, m)
        _state_sheets(b, lines, "FLIPKART", "FL", ["STATE", "QTY", "TV", "TAX AMOUNT", "TAX RATE"], -1.0, upper=False, title=False)
    _state_sheets(b, lines, "MYNTRA", "MYNTRA", ["STATE", "QTY", "Base Value", "Total Tax", "Rate"], 1.0, upper=True, title=True)
    if moved is not None:
        _sjit_moves(b, moved)
    if not separate:
        _ajio(b, m)
        for portal, upper, sign in (("MEESHO", True, 1.0), ("NYKAA", False, 1.0), ("SNAPDEAL", False, -1.0)):
            _pivot(b, f"{portal}_SALE", lines, portal, SALE, 1.0, upper)
            _pivot(b, f"{portal}_RETURN", lines, portal, RETURN, sign, upper)
    b.close()
    return path
