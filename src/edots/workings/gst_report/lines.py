"""The portals' month files -> one table of GST lines, one of TCS, one of TDS, and the stock transfers.

A file is known by its columns, not by its name, so a download may be called anything. Every rule below was checked
against the owner's hand-made GST REPORT (November 2026; Snapdeal: September 2026), figure for figure:

  Myntra    sale = GSTR PACKED, return = GSTR RTO + GSTR RT; value `base_value` (without the GTA fee)
  Flipkart  Sales Report: Sale and Return Cancellation are sale, Return and Cancellation are return. Its Cash Back
            Report corrects the value: Credit Note adds to the sale, Debit Note to the return, without pieces
  AJIO      sale = invoices of the month, Base Price x Shipped QTY (a line not shipped keeps a price there);
            return = credit notes generated in the month, Credit Note Value less its tax (the Pre Tax column is a piece's)
  Meesho    tcs_sales and tcs_sales_return
  Nykaa     a line counts when Nykaa counted its TCS: above 0 = sale, below 0 = return
  Amazon    MTR B2C: Shipment and Refund (Cancel and free replacements left out)
  Snapdeal  Total_Suboders and Returns
  SJIT      Myntra's STN / RTV movement files: transfers between the seller's own GSTINs, not sales

Values are positive for sale and for return (net = sale - return).
"""
from __future__ import annotations

import logging
import re
import zipfile
from dataclasses import dataclass, field
from datetime import date, timedelta
from pathlib import Path
from typing import TYPE_CHECKING

from ..core.tables import pany_date, pnum, read_excel_text, read_text_csv, sheet_names
from ..portals.myntra import ACCOUNTS, SELLERS

if TYPE_CHECKING:
    import polars as pl

log = logging.getLogger("bindal.gst")

SALE, RETURN = "SALE", "RETURN"
PORTALS = ["FLIPKART", "MYNTRA", "AJIO", "MEESHO", "NYKAA", "AMAZON", "SNAPDEAL"]
SEPARATE = {"EXIM": "BINDAL EXIM"}      # a Myntra account of another company: a workbook of its own
AJIO_TDS = 0.001                        # AJIO pays an invoice less 0.1 % (checked line by line on its ledger)

# GST state codes, the first two digits of a GSTIN
STATES = {"01": "Jammu & Kashmir", "02": "Himachal Pradesh", "03": "Punjab", "04": "Chandigarh", "05": "Uttarakhand", "06": "Haryana",
          "07": "Delhi", "08": "Rajasthan", "09": "Uttar Pradesh", "10": "Bihar", "11": "Sikkim", "12": "Arunachal Pradesh",
          "13": "Nagaland", "14": "Manipur", "15": "Mizoram", "16": "Tripura", "17": "Meghalaya", "18": "Assam", "19": "West Bengal",
          "20": "Jharkhand", "21": "Odisha", "22": "Chhattisgarh", "23": "Madhya Pradesh", "24": "Gujarat",
          "26": "Dadra & Nagar Haveli and Daman & Diu", "27": "Maharashtra", "29": "Karnataka", "30": "Goa", "31": "Lakshadweep",
          "32": "Kerala", "33": "Tamil Nadu", "34": "Puducherry", "35": "Andaman & Nicobar Islands", "36": "Telangana",
          "37": "Andhra Pradesh", "38": "Ladakh", "97": "Other Territory"}
# the short names of the owner's sheets (FL_KR, MYNTRA_WB ...); AJIO writes the state in its invoice number (AF26GJ...)
SHORT = {"06": "HR", "24": "GJ", "29": "KR", "27": "MH", "19": "WB", "07": "DL", "09": "UP", "33": "TN", "36": "TS", "37": "AP",
         "32": "KL", "08": "RJ", "03": "PB", "23": "MP", "10": "BR", "18": "AS", "21": "OD", "20": "JH", "22": "CG", "30": "GA"}
OTHER_NAMES = {"PONDICHERRY": "34", "ORISSA": "21", "UTTARANCHAL": "05", "CHATTISGARH": "22", "NEWDELHI": "07", "DADRANAGARHAVELI": "26",
               "DAMANDIU": "26", "THEDADRANAGARHAVELIDAMANDIU": "26", "ANDAMANNICOBARISLAND": "35", "ANDAMANNICOBAR": "35", "TELENGANA": "36",
               "KERALAM": "32", "PUDUCHERRY": "34", "NCTOFDELHI": "07"}


def _key(name: str) -> str:
    return re.sub(r"[^A-Z]", "", re.sub(r"\bAND\b|&", "", name.upper()))


_CODES = {**{_key(n): c for c, n in STATES.items()}, **OTHER_NAMES}


def state_name(value: str | None) -> str:
    """One spelling a state, from a portal's name ("PONDICHERRY", "Jammu and Kashmir") or its GST code ("29"); a name
    not known stays as it is, an empty one is "-"."""
    text = (value or "").strip()
    if not text or text == "-":
        return "-"
    code = text.zfill(2) if text.isdigit() else _CODES.get(_key(text), "")
    return STATES.get(code, text)


def gstin_state(gstin: str) -> str:
    return STATES.get(gstin[:2], "-")


# ---------------------------------------------------------------- files

# what a table is -> the columns that say so; the first that fits wins. A sheet name decides where two tables share their columns
KINDS: list[tuple[str, set[str]]] = [
    ("myntra packed", {"customer_delivery_state_code", "order_packed_date", "base_value", "seller_gstin", "base_amount"}),
    ("myntra rto", {"order_cancel_date", "customer_state", "base_value", "seller_gstin", "base_amount"}),
    ("myntra rt", {"fr_refunded_date", "delivery_state", "base_value", "seller_gstin", "base_amount", "Qty"}),
    ("myntra payments", {"customer_paid_amt", "TDS", "Order_Type", "Seller_Id"}),
    ("flipkart sales", {"Event Sub Type", "Seller GSTIN", "Taxable Value (Final Invoice Amount -Taxes)", "Buyer Invoice Date"}),
    ("flipkart cash back", {"Document Type", "Document Sub Type", "Seller GSTIN", "Taxable Value", "Invoice Date"}),
    ("meesho return", {"cancel_return_date", "total_taxable_sale_value", "end_customer_state_new", "gstin"}),
    ("meesho sale", {"total_taxable_sale_value", "end_customer_state_new", "gstin"}),
    ("nykaa orders", {"FinalStatus", "base_value", "TCS", "Child Vendor GST"}),
    ("amazon b2c", {"Seller Gstin", "Transaction Type", "Tax Exclusive Gross", "Ship To State"}),
    ("amazon transfer", {"Gstin Of Receiver", "Gstin Of Supplier", "Taxable Value"}),
    ("sjit stn", {"stn_id", "src_gst_number", "dest_gst_number", "invoice_number"}),
    ("sjit rtv", {"rstn_id", "src_wh_gst", "invoice_number"}),
    ("ajio orders", {"Seller Invoice No", "Shipped QTY", "Order Qty", "Base Price", "CGST_AMOUNT"}),
    ("ajio gst", {"Seller Invoice No", "Shipped QTY", "Total Price", "CGST AMOUNT"}),
    ("ajio returns", {"Credit Note Number", "Credit Note Generation Date", "RETURN ORDER NUMBER"}),
    ("ajio payments", {"DT", "REFERENCE", "DOCDATE", "AMOUNT"}),
]
SNAPDEAL_SHEETS = {"Total_Suboders": "snapdeal sale", "Returns": "snapdeal return", "TCS": "snapdeal tcs",
                   "Non Order Transactions": "snapdeal other"}


@dataclass
class Table:
    kind: str
    file: str
    sheet: str
    df: "pl.DataFrame"


def _clean(df: "pl.DataFrame") -> "pl.DataFrame":
    import polars as pl
    names = [str(c).strip() for c in df.columns]
    if len(set(names)) == len(names):
        df = df.rename(dict(zip(df.columns, names, strict=True)))
    return df.with_columns(pl.all().cast(pl.Utf8))


def kind_of(columns: list[str], sheet: str = "") -> str:
    have = set(columns)
    if sheet in SNAPDEAL_SHEETS and {"Seller Code", "Transaction Type"} <= have:
        return SNAPDEAL_SHEETS[sheet]
    return next((kind for kind, need in KINDS if need <= have), "")


def read_file(path: Path, work: Path) -> list[Table]:
    """The tables of a file that the GST report uses (a zip: of the files in it)."""
    ext = path.suffix.lower()
    if ext == ".zip":
        out = []
        with zipfile.ZipFile(path) as z:
            for i, info in enumerate(z.infolist()):
                inner = Path(info.filename).name
                if info.is_dir() or Path(inner).suffix.lower() not in (".csv", ".xlsx", ".xlsb", ".xls"):
                    continue
                to = work / f"{path.stem}_{i}{Path(inner).suffix.lower()}"      # never the archive's own path
                to.write_bytes(z.read(info))
                out += [Table(t.kind, path.name, t.sheet, t.df) for t in read_file(to, work)]
        return out
    if ext == ".csv":
        df = _clean(read_text_csv(path))
        kind = kind_of(df.columns)
        return [Table(kind, path.name, "", df)] if kind else []
    if ext not in (".xlsx", ".xlsb", ".xls", ".xlsm"):
        return []
    out = []
    for sheet in sheet_names(path):
        try:
            df = _clean(read_excel_text(path, sheet))
        except Exception as exc:  # noqa: BLE001 - a sheet with nothing in it, a picture sheet
            log.info("%s / %s not read: %s", path.name, sheet, str(exc).splitlines()[0][:100])
            continue
        kind = kind_of(df.columns, sheet)
        if kind:
            out.append(Table(kind, path.name, sheet, df))
    return out


# ---------------------------------------------------------------- the month

@dataclass
class Tds:
    portal: str
    account: str
    amount: float
    source: str


@dataclass
class Month:
    """Everything the month's files gave. Tables are Polars; a part no file gave is named in `missing`."""
    month: date
    lines: list["pl.DataFrame"] = field(default_factory=list)
    tcs: list["pl.DataFrame"] = field(default_factory=list)
    tds: list[Tds] = field(default_factory=list)
    b2b: "pl.DataFrame | None" = None               # Flipkart's lines with a buyer's GSTIN (they are in `lines` too)
    transfers: list["pl.DataFrame"] = field(default_factory=list)
    ajio_sale: "pl.DataFrame | None" = None         # an invoice a line
    ajio_return: "pl.DataFrame | None" = None       # a credit note a line
    missing: dict[str, list[str]] = field(default_factory=dict)     # portal -> what is not there
    refused: list[str] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)

    @property
    def last(self) -> date:
        return (self.month.replace(day=28) + timedelta(days=4)).replace(day=1) - timedelta(days=1)

    def lack(self, portal: str, what: str) -> None:
        if what not in self.missing.setdefault(portal, []):
            self.missing[portal].append(what)


LINE = ["PORTAL", "ACCOUNT", "GSTIN", "KIND", "STATE", "RATE", "QTY", "TAXABLE", "IGST", "CGST", "SGST"]
TCS = ["PORTAL", "ACCOUNT", "GSTIN", "KIND", "ON", "IGST", "CGST", "SGST"]
MOVE = ["PORTAL", "FROM", "TO", "TYPE", "QTY", "TAXABLE", "RATE", "IGST", "CGST", "SGST", "INVOICE", "DATE", "FROM WH", "TO WH", "IRN"]


def _states(e: "pl.Expr") -> "pl.Expr":
    import polars as pl
    return e.map_elements(state_name, return_dtype=pl.Utf8, skip_nulls=False)


def _n(name: str) -> "pl.Expr":
    import polars as pl
    return pnum(pl.col(name)).fill_null(0.0)


def _split(tax: "pl.Expr", inter: "pl.Expr") -> list["pl.Expr"]:
    """IGST, CGST and SGST of a line's whole tax."""
    import polars as pl
    return [pl.when(inter).then(tax).otherwise(0.0).alias("IGST"), pl.when(inter).then(0.0).otherwise(tax / 2).alias("CGST"),
            pl.when(inter).then(0.0).otherwise(tax / 2).alias("SGST")]


def of_month(day: "pl.Expr", m: Month) -> "pl.Expr":
    return day.dt.date().is_between(m.month, m.last)


def _wrong_month(m: Month, t: Table, day: "pl.Expr") -> bool:
    """A file of another month put in this month's folder is refused, by name: most of its lines are of other days."""
    import polars as pl
    d = t.df.select(day.alias("d")).drop_nulls()
    if not d.height:
        return False
    share = d.select(of_month(pl.col("d"), m).mean()).item()
    if share >= 0.5:
        return False
    m.refused.append(f"{t.file}: its lines are not of {m.month:%b-%y}, so it is not used")
    return True


def _unique(tables: list[Table]) -> list[Table]:
    """The same download put in the folder twice ("X.csv", "X (1).csv") counts once."""
    out: list[Table] = []
    for t in tables:
        if not any(t.df.equals(o.df) for o in out):
            out.append(t)
    return out


def _merge(frames: list["pl.DataFrame"], key: list[str]) -> "pl.DataFrame":
    """Reports that can overlap as one, the later one's line winning. The same line twice inside one report is two
    lines (two pieces of a SKU can have a line each), so a line is known by its key and its number in the report."""
    import polars as pl
    numbered = [f.with_columns(pl.int_range(pl.len()).over(key).alias("_no")) for f in frames]
    return pl.concat(numbered, how="diagonal_relaxed").unique([*key, "_no"], keep="last", maintain_order=True).drop("_no")


def _day8(name: str) -> "pl.Expr":
    import polars as pl
    return pl.col(name).str.replace_all("-", "").str.slice(0, 8).str.to_datetime("%Y%m%d", strict=False, time_unit="us")


def myntra(m: Month, tables: list[Table], accounts: list[str]) -> None:
    import polars as pl
    account_of = {str(i): a for a, i in SELLERS.items()}
    have: set[tuple[str, str]] = set()
    for what, kind, day, state, qty in (("PACKED", SALE, "order_packed_date", "customer_delivery_state_code", "quantity"),
                                        ("RTO", RETURN, "order_cancel_date", "customer_state", "quantity"),
                                        ("RT", RETURN, "fr_refunded_date", "delivery_state", "Qty")):
        for t in _unique([t for t in tables if t.kind == f"myntra {what.lower()}"]):
            ids = t.df["seller_id"].drop_nulls().unique().to_list()
            names = {account_of.get(i, i) for i in ids}
            if not t.df.height or _wrong_month(m, t, _day8(day)):
                continue
            if len(names) != 1 or not names <= set(SELLERS):
                m.refused.append(f"{t.file}: its seller id is not one of the Myntra accounts ({', '.join(sorted(names)) or 'none'})")
                continue
            account = names.pop()
            if (account, what) in have:
                m.refused.append(f"{t.file}: a second, different GSTR {what} file of {account}; only the first is used")
                continue
            have.add((account, what))
            inter = _n("igst_rate") > 0
            m.lines.append(t.df.select(
                pl.lit("MYNTRA").alias("PORTAL"), pl.lit(account).alias("ACCOUNT"), pl.col("seller_gstin").alias("GSTIN"), pl.lit(kind).alias("KIND"),
                _states(pl.col(state)).alias("STATE"), _n("tax_rate").alias("RATE"), _n(qty).alias("QTY"), _n("base_value").alias("TAXABLE"),
                *_split(_n("tax_amount"), inter)))
            m.tcs.append(t.df.select(
                pl.lit("MYNTRA").alias("PORTAL"), pl.lit(account).alias("ACCOUNT"), pl.col("seller_gstin").alias("GSTIN"), pl.lit(kind).alias("KIND"),
                _n("base_amount").alias("ON"), _n("igst_tcs_amount").alias("IGST"), _n("cgst_tcs_amount").alias("CGST"),
                _n("sgst_tcs_amount").alias("SGST")))
    for a in accounts:
        lack = [w for w in ("PACKED", "RTO", "RT") if (a, w) not in have]
        if lack:
            m.lack(SEPARATE.get(a, "MYNTRA"), f"Myntra {a} GSTR {' + '.join(lack)}")
    for t in _unique([t for t in tables if t.kind == "myntra payments"]):
        for (seller,), g in t.df.group_by("Seller_Id"):
            account = account_of.get(str(seller).removesuffix(".0"))
            if account not in accounts:
                continue
            sign = pl.when(pl.col("Order_Type").str.to_lowercase() == "reverse").then(-1.0).otherwise(1.0)
            m.tds.append(Tds("MYNTRA", account, g.select((_n("TDS") * sign).sum()).item(), "payouts of the month: kept on orders less given back on returns"))


FK_VALUE = "Taxable Value (Final Invoice Amount -Taxes)"


def flipkart(m: Month, tables: list[Table]) -> None:
    import polars as pl
    sales = [t for t in _unique([t for t in tables if t.kind == "flipkart sales"]) if not _wrong_month(m, t, pany_date(pl.col("Buyer Invoice Date")))][:1]
    if not sales:
        m.lack("FLIPKART", "Flipkart Sales Report")
        return
    cash = [t for t in _unique([t for t in tables if t.kind == "flipkart cash back"]) if t.file == sales[0].file][:1]
    if not cash:
        m.lack("FLIPKART", "the Cash Back Report sheet of Flipkart's Sales Report")
    tds = 0.0
    blank: list[tuple] = []
    for t, event, sold, back, value, qty in (
            [(sales[0], "Event Sub Type", ("Sale", "Return Cancellation"), ("Return", "Cancellation"), FK_VALUE, "Item Quantity")]
            + [(t, "Document Type", ("Credit Note",), ("Debit Note",), "Taxable Value", None) for t in cash]):
        unknown = sorted(set(t.df[event].drop_nulls().unique()) - {*sold, *back})
        if unknown:
            m.lack("FLIPKART", f"Flipkart lines of a kind not known yet: {', '.join(unknown)}")
        df = t.df.filter(pl.col(event).is_in([*sold, *back])).with_columns(
            pl.when(pl.col(event).is_in(sold)).then(pl.lit(SALE)).otherwise(pl.lit(RETURN)).alias("KIND")).with_columns(
            pl.when(pl.col("KIND") == SALE).then(1.0).otherwise(-1.0).alias("sign"))
        s, sgst = pl.col("sign"), "SGST Amount (Or UTGST as applicable)"
        head = [pl.lit("FLIPKART").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pl.col("Seller GSTIN").str.strip_chars("' ").alias("GSTIN"), pl.col("KIND")]
        own = pl.col("GSTIN").str.slice(0, 2).replace_strict(STATES, default="-")
        # a line without the customer's state: the billing state, the buyer's own GSTIN, or our state when the tax is CGST + SGST
        state = pl.coalesce(*[pl.when(e != "-").then(e) for e in (
            _states(pl.col("Customer's Delivery State")), *([_states(pl.col("Customer's Billing State"))] if "Customer's Billing State" in df.columns else []),
            pl.col("Business GST Number").fill_null("").str.slice(0, 2).replace_strict(STATES, default="-"),
            pl.when(_n("CGST Amount") != 0).then(own).otherwise(pl.lit("-")))], pl.lit("-"))
        df = df.with_columns(head[2]).with_columns(state.alias("STATE"))
        blank += df.filter(pl.col("STATE") == "-").select((_n(value).abs()).alias("v"), pl.col("Order ID").alias("o")).rows()
        m.lines.append(df.select(
            *head, "STATE",
            (_n("IGST Rate") + _n("CGST Rate") + _n("SGST Rate (or UTGST as applicable)")).alias("RATE"),
            (_n(qty) if qty else pl.lit(0.0)).alias("QTY"), (_n(value) * s).alias("TAXABLE"),
            (_n("IGST Amount") * s).alias("IGST"), (_n("CGST Amount") * s).alias("CGST"), (_n(sgst) * s).alias("SGST")))
        m.tcs.append(df.select(*head, (_n(value) * s).alias("ON"), (_n("TCS IGST Amount") * s).alias("IGST"), (_n("TCS CGST Amount") * s).alias("CGST"),
                               (_n("TCS SGST Amount") * s).alias("SGST")))
        # the TDS column has no sign: a return's TDS is given back, as its value is
        tds += df.select((_n("TDS Amount").abs() * _n(value).sign()).sum()).item() or 0.0
    if blank:
        orders = sorted({str(o) for _, o in blank if o})
        m.notes.append(f"Flipkart: {len(blank)} lines (value {sum(v for v, _ in blank):,.2f}) with IGST name no customer state; they are under \"-\" and need a place of "
                       f"supply before GSTR-1 is filed. Orders: {', '.join(orders[:20])}" + (" ..." if len(orders) > 20 else ""))
    m.tds.append(Tds("FLIPKART", "", tds, "Sales Report: on sales less on returns of the month"))
    m.b2b = sales[0].df.filter(pl.col("Business GST Number").fill_null("").str.strip_chars().str.len_chars() > 5)


def meesho(m: Month, tables: list[Table]) -> None:
    import polars as pl
    for kind, what in ((SALE, "sale"), (RETURN, "return")):
        found = []
        for t in _unique([t for t in tables if t.kind == f"meesho {what}"]):
            if t.df.height and t.df.select((_n("month_number") == m.month.month).mean()).item() < 0.5:
                m.refused.append(f"{t.file}: its lines are not of {m.month:%b-%y}, so it is not used")
                continue
            found.append(t)
        if not found:
            m.lack("MEESHO", f"Meesho tcs_sales{'_return' if kind == RETURN else ''}")
            continue
        df = found[0].df.with_columns(_states(pl.col("end_customer_state_new")).alias("STATE"),
                                      pl.col("gstin").str.slice(0, 2).replace_strict(STATES, default="-").alias("own"))
        m.lines.append(df.select(pl.lit("MEESHO").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pl.col("gstin").alias("GSTIN"), pl.lit(kind).alias("KIND"),
                                 pl.col("STATE"), _n("gst_rate").alias("RATE"), _n("quantity").alias("QTY"), _n("total_taxable_sale_value").alias("TAXABLE"),
                                 *_split(_n("tax_amount"), pl.col("STATE") != pl.col("own"))))


MONTHS = ["JANUARY", "FEBRUARY", "MARCH", "APRIL", "MAY", "JUNE", "JULY", "AUGUST", "SEPTEMBER", "OCTOBER", "NOVEMBER", "DECEMBER"]


def nykaa(m: Month, tables: list[Table]) -> None:
    """Two files a month, the 1st to the 15th and the 16th to the end; the sheet name says which."""
    import polars as pl
    halves: dict[str, Table] = {}
    for t in _unique([t for t in tables if t.kind == "nykaa orders"]):
        name = t.sheet.upper().replace(" ", "_")
        if MONTHS[m.month.month - 1][:3] != name[:3]:
            m.refused.append(f"{t.file}: its sheet {t.sheet} is not of {m.month:%b-%y}, so it is not used")
            continue
        found = re.search(r"_(\d+)_TO_(\d+)", name)
        half = "1 to 15" if found and int(found.group(1)) == 1 and int(found.group(2)) <= 16 else "16 to the end" if found and int(found.group(1)) > 1 else "whole"
        if half in halves:
            m.refused.append(f"{t.file}: a second, different Nykaa file for {half}; only the first is used")
            continue
        halves[half] = t
    if "whole" not in halves:
        for half in ("1 to 15", "16 to the end"):
            if half not in halves:
                m.lack("NYKAA", f"Nykaa file, {half}")
    for t in halves.values():
        df = t.df.filter(_n("TCS") != 0).with_columns(pl.when(_n("TCS") > 0).then(pl.lit(SALE)).otherwise(pl.lit(RETURN)).alias("KIND"))
        head = [pl.lit("NYKAA").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pl.col("Child Vendor GST").alias("GSTIN"), pl.col("KIND")]
        inter = _n("igst") > 0
        m.lines.append(df.select(*head, _states(pl.col("order_shipping_state")).alias("STATE"), _n("tax_percent").alias("RATE"), _n("Quantity").alias("QTY"),
                                 _n("base_value").alias("TAXABLE"), *_split(_n("tax_amount"), inter)))
        m.tcs.append(df.select(*head, _n("base_value").alias("ON"), *_split(_n("TCS").abs(), inter)))


def amazon(m: Month, tables: list[Table]) -> None:
    import polars as pl
    found = [t for t in _unique([t for t in tables if t.kind == "amazon b2c"]) if not _wrong_month(m, t, pany_date(pl.col("Invoice Date")))]
    if not found:
        m.lack("AMAZON", "Amazon MTR B2C")
    for t in found[:1]:
        kind = pl.col("Transaction Type").str.to_uppercase()
        df = t.df.filter(kind.is_in(["SHIPMENT", "REFUND"])).with_columns(
            pl.when(kind == "SHIPMENT").then(pl.lit(SALE)).otherwise(pl.lit(RETURN)).alias("KIND")).with_columns(
            pl.when(pl.col("KIND") == SALE).then(1.0).otherwise(-1.0).alias("sign"))
        s = pl.col("sign")
        head = [pl.lit("AMAZON").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pl.col("Seller Gstin").alias("GSTIN"), pl.col("KIND")]
        rate = (_n("Igst Rate") + _n("Cgst Rate") + pl.max_horizontal(_n("Sgst Rate"), _n("Utgst Rate"))) * 100
        value = _n("Tax Exclusive Gross")
        m.lines.append(df.select(*head, _states(pl.col("Ship To State")).alias("STATE"), rate.round(2).alias("RATE"), _n("Quantity").alias("QTY"),
                                 (value * s).alias("TAXABLE"), *_split(_n("Total Tax Amount") * s, _n("Igst Rate") > 0)))
        m.tcs.append(df.select(*head, (value * s).alias("ON"), (_n("Tcs Igst Amount") * s).alias("IGST"), (_n("Tcs Cgst Amount") * s).alias("CGST"),
                               ((_n("Tcs Sgst Amount") + _n("Tcs Utgst Amount")) * s).alias("SGST")))
    for t in _unique([t for t in tables if t.kind == "amazon transfer"])[:1]:
        if t.df.height and not _wrong_month(m, t, pany_date(pl.col("Invoice Date"))):
            m.transfers.append(t.df.select(
                pl.lit("AMAZON").alias("PORTAL"), pl.col("Gstin Of Supplier").alias("FROM"), pl.col("Gstin Of Receiver").alias("TO"),
                pl.col("Transaction Type").alias("TYPE"), _n("Quantity").alias("QTY"), _n("Taxable Value").alias("TAXABLE"),
                ((_n("Igst Rate") + _n("Cgst Rate") + _n("Sgst Rate") + _n("Utgst Rate")) * 100).round(2).alias("RATE"),
                _n("Igst Amount").alias("IGST"), _n("Cgst Amount").alias("CGST"), (_n("Sgst Amount") + _n("Utgst Amount")).alias("SGST"),
                pl.col("Invoice Number").alias("INVOICE"), pany_date(pl.col("Invoice Date")).dt.date().alias("DATE"),
                (pl.col("Ship From Fc").fill_null("") + " " + pl.col("Ship From Postal Code").fill_null("")).str.strip_chars().alias("FROM WH"),
                pl.coalesce("Ship To Fc", "Ship To City").fill_null("").alias("TO WH"), pl.col("Irn Number").alias("IRN")))


def snapdeal(m: Month, tables: list[Table]) -> None:
    import polars as pl
    day = pl.col("Transaction Date").str.to_datetime("%d-%b-%Y", strict=False, time_unit="us")
    for kind, what in ((SALE, "sale"), (RETURN, "return")):
        found = [t for t in _unique([t for t in tables if t.kind == f"snapdeal {what}"]) if not _wrong_month(m, t, day)][:1]
        if not found:
            m.lack("SNAPDEAL", "Snapdeal GSTR file")
            continue
        sign = 1.0 if kind == SALE else -1.0
        df = found[0].df.filter(pl.col("Sub Order No").fill_null("") != "")
        m.lines.append(df.select(
            pl.lit("SNAPDEAL").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pl.col("Seller GSTN").alias("GSTIN"), pl.lit(kind).alias("KIND"),
            _states(pl.col("Customer State")).alias("STATE"), (_n("IGST Rate") + _n("CGST Rate") + _n("SGST Rate") + _n("UTGST Rate")).alias("RATE"),
            pl.lit(1.0).alias("QTY"), (_n("Taxable Amount") * sign).alias("TAXABLE"), (_n("IGST") * sign).alias("IGST"), (_n("CGST") * sign).alias("CGST"),
            ((_n("SGST") + _n("UTGST")) * sign).alias("SGST")))
    for t in _unique([t for t in tables if t.kind == "snapdeal tcs"])[:1]:
        if _wrong_month(m, t, day):
            continue
        # Snapdeal writes the TCS it keeps below 0 and the TCS it gives back above 0
        df = t.df.filter(pl.col("Sub Order No").fill_null("") != "")
        kind = pl.when(_n("Taxable Amount") < 0).then(pl.lit(SALE)).otherwise(pl.lit(RETURN)).alias("KIND")
        m.tcs.append(df.select(pl.lit("SNAPDEAL").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pl.col("Seller GSTIN").alias("GSTIN"), kind,
                               _n("Taxable Amount").abs().alias("ON"), _n("IGST").abs().alias("IGST"), _n("CGST").abs().alias("CGST"),
                               (_n("SGST") + _n("UTGST")).abs().alias("SGST")))
    for t in _unique([t for t in tables if t.kind == "snapdeal other"])[:1]:
        if not _wrong_month(m, t, day):
            kept = t.df.filter(pl.col("Transaction Type").fill_null("").str.contains(" TDS ")).select((-_n("Gross Amount")).sum()).item() or 0.0
            m.tds.append(Tds("SNAPDEAL", "", kept, "TDS lines of the month: kept on sales less given back on returns"))


def ajio(m: Month, tables: list[Table]) -> None:
    """tables: the later file wins where two hold the same line (the caller gives the oldest first)."""
    import polars as pl
    orders = [t.df for t in tables if t.kind == "ajio orders"]
    gstin = ""
    if not orders:
        m.lack("AJIO", "AJIO order report")
    else:
        df = _merge(orders, ["FWD Seller Order NO", "JioCode", "Seller Invoice No"])
        df = df.with_columns(pany_date(pl.col("Seller Invoice Date")).alias("day")).filter(of_month(pl.col("day"), m))
        rate = _n("CGST_PERCENTAGE") + _n("SGST_PERCENTAGE") + _n("IGST_PERCENTAGE")
        part = pl.when(_n("Order Qty") > 0).then(_n("Shipped QTY") / _n("Order Qty")).otherwise(1.0)
        shipped = df.filter(_n("Shipped QTY") > 0)
        left = df.filter(~pl.col("Seller Invoice No").is_in(shipped["Seller Invoice No"].to_list()))
        if left.height:
            m.notes.append(f"AJIO: {left['Seller Invoice No'].n_unique()} invoices of the month with nothing shipped are left out (value "
                           f"{left.select(_n('Total Value').sum()).item():,.2f} with tax)")
        m.ajio_sale = shipped.group_by("Seller Invoice No", maintain_order=True).agg(
            rate.max().alias("RATE"), _n("Shipped QTY").sum().alias("QTY"), (_n("Base Price") * _n("Shipped QTY")).sum().alias("TAXABLE"),
            (_n("CGST_AMOUNT") * part).sum().alias("CGST"), (_n("SGST_AMOUNT") * part).sum().alias("SGST"), (_n("IGST_AMOUNT") * part).sum().alias("IGST"),
            pl.col("day").min().dt.date().alias("DATE"), pl.col("Cust Invoice No").drop_nulls().first().alias("AJIO INVOICE")).sort("DATE", "Seller Invoice No")
        # tax inside the state: the seller's GSTIN is of the state AJIO bills from, which its invoice number names (AF26GJ...)
        codes = {v: k for k, v in SHORT.items()} | {"KA": "29", "CT": "22"}
        found = m.ajio_sale.filter(pl.col("CGST") > 0)["AJIO INVOICE"].str.extract(r"^[A-Z]+\d\d([A-Z]{2})", 1).drop_nulls().unique().to_list()
        gstin = codes.get(found[0], "") if len(found) == 1 else ""
        m.lines.append(_ajio_lines(m.ajio_sale, SALE, gstin))
    notes = [t.df for t in tables if t.kind == "ajio returns"]
    if not notes:
        m.lack("AJIO", "AJIO return (RTV) report")
    else:
        df = _merge([n.filter(pl.col("Credit Note Number").fill_null("").str.strip_chars() != "") for n in notes],
                    ["RETURN ORDER NUMBER", "JioCode", "Credit Note Number", "FWD B2B INVOICE No"])
        df = df.with_columns(pany_date(pl.col("Credit Note Generation Date")).alias("day")).filter(of_month(pl.col("day"), m))
        m.ajio_return = df.group_by("Credit Note Number", maintain_order=True).agg(
            (_n("CGST PERCENTAGE") + _n("SGST PERCENTAGE") + _n("IGST PERCENTAGE")).max().alias("RATE"), _n("Return QTY").sum().alias("QTY"),
            (_n("Credit Note Value") - _n("Credit Note Tax Value")).sum().alias("TAXABLE"), _n("CGST AMOUNT").sum().alias("CGST"),
            _n("SGST AMOUNT").sum().alias("SGST"), _n("IGST AMOUNT").sum().alias("IGST"), pl.col("day").min().dt.date().alias("DATE")).sort("DATE", "Credit Note Number")
        m.lines.append(_ajio_lines(m.ajio_return, RETURN, gstin))
    _ajio_ledger(m, [t.df for t in tables if t.kind == "ajio payments"])
    _ajio_portal_gst(m, [t for t in _unique([t for t in tables if t.kind == "ajio gst"]) if not _wrong_month(m, t, pany_date(pl.col("Seller Invoice Date")))])


def _ajio_lines(docs: "pl.DataFrame", kind: str, gstin: str) -> "pl.DataFrame":
    """AJIO buys the goods on the seller's invoice: one buyer, in one state."""
    import polars as pl
    return docs.select(pl.lit("AJIO").alias("PORTAL"), pl.lit("").alias("ACCOUNT"), pl.lit(gstin).alias("GSTIN"), pl.lit(kind).alias("KIND"),
                       pl.lit(STATES.get(gstin, "-")).alias("STATE"), "RATE", "QTY", "TAXABLE", "IGST", "CGST", "SGST")


def _ajio_ledger(m: Month, ledgers: list["pl.DataFrame"]) -> None:
    """AJIO's own ledger (SRM) as a check, and the TDS it kept: G4 = an invoice less 0.1 %, IC = a credit note."""
    import polars as pl
    if not ledgers:
        m.notes.append("AJIO's ledger of the month is not there: the invoices are not checked against it, and its TDS is not known")
        return
    df = pl.concat(ledgers, how="diagonal_relaxed").with_columns(_n("AMOUNT").alias("amount"))
    paid, back = df.filter(pl.col("DT") == "G4"), df.filter(pl.col("DT") == "IC")
    if paid.height:
        m.tds.append(Tds("AJIO", "", paid["amount"].abs().sum() * AJIO_TDS / (1 - AJIO_TDS), "ledger: 0.1 % kept on each invoice of the month, not given back on returns"))
    if m.ajio_sale is not None:
        first = pl.col("DOCDATE").str.to_datetime("%d.%m.%Y", strict=False, time_unit="us")
        known = set(m.ajio_sale["Seller Invoice No"])
        ledger = set(paid.filter(of_month(first, m))["REFERENCE"].drop_nulls())
        short = ledger - known
        m.notes.append(f"AJIO check: its ledger has {len(ledger):,} invoices in the month, this report {len(known):,}; {len(short):,} of the ledger's are not "
                       "here (nothing shipped, or invoiced on another day)")
    if m.ajio_return is not None and back.height:
        value = m.ajio_return.select((pl.col("TAXABLE") + pl.col("CGST") + pl.col("SGST") + pl.col("IGST")).sum()).item()
        m.notes.append(f"AJIO check: its ledger took back {back.height:,} credit notes of {back['amount'].abs().sum():,.0f} in the month by posting day, this report has "
                       f"{m.ajio_return.height:,} of {value:,.0f} by the credit note's day")


def _ajio_portal_gst(m: Month, tables: list[Table]) -> None:
    """The portal's own GST report, when it was put in the folder: the sale is compared with it."""
    import polars as pl
    if not tables or m.ajio_sale is None:
        return
    theirs = tables[0].df.filter(_n("Shipped QTY") > 0).group_by("Seller Invoice No").agg(_n("Total Price").sum().alias("theirs"))
    both = m.ajio_sale.join(theirs, on="Seller Invoice No", how="full", coalesce=True)
    differ = both.filter((pl.col("TAXABLE").fill_null(0) - pl.col("theirs").fill_null(0)).abs() > 0.05)
    m.notes.append(f"AJIO check: {both.height - differ.height:,} of {both.height:,} invoices agree with the portal's GST report"
                   + (f"; different: {', '.join(sorted(differ['Seller Invoice No'])[:8])}" + (" ..." if differ.height > 8 else "") if differ.height else ""))


def sjit(m: Month, tables: list[Table], made: date | None) -> None:
    """Myntra's movement files: a transfer between two of the seller's GSTINs is an invoice, one inside a GSTIN a delivery challan.
    made: the day of the newest file; one made before the month was over does not hold the whole month."""
    import polars as pl
    stn = [t.df for t in tables if t.kind == "sjit stn"]
    rtv = [t.df for t in tables if t.kind == "sjit rtv"]
    if not stn or made is None or made <= m.last:
        m.lack("SJIT", "SJIT STN movement file" if not stn or made is None else f"SJIT movement files after {made:%d %b} (the newest was made that day)")
    tax = _n("landed_price") - _n("list_price")
    if stn:
        df = pl.concat(stn, how="diagonal_relaxed").with_columns(pany_date(pl.col("invoice_creation_date")).alias("day"))
        df = df.filter(of_month(pl.col("day"), m) & (pl.col("src_gst_number") != pl.col("dest_gst_number")))
        # a later file can lack the IRN an earlier one had
        irn = df.filter(pl.col("irn").is_not_null()).group_by("invoice_number").agg(pl.col("irn").last())
        df = df.unique(["item_id", "invoice_number"], keep="last", maintain_order=True)
        m.transfers.append(_moves(df, "src_gst_number", pl.col("dest_gst_number"), "Stock Transfer", pl.col("source_warehouse_name"),
                                  pl.col("destination_warehouse_name"), tax).drop("IRN").join(irn.rename({"invoice_number": "INVOICE", "irn": "IRN"}),
                                                                                             on="INVOICE", how="left").select(MOVE))
    if rtv:
        df = pl.concat(rtv, how="diagonal_relaxed").with_columns(pany_date(pl.col("invoice_creation__date")).alias("day"))
        df = df.filter(of_month(pl.col("day"), m)).unique(["core_item_id", "invoice_number"], keep="last", maintain_order=True)
        # Myntra does not write the receiver's GSTIN here; the owner's sheet says CONFIRM too
        m.transfers.append(_moves(df, "src_wh_gst", pl.lit("CONFIRM"), "RTV", pl.col("src_wh_name"), pl.lit("Seller location"), tax))
    without = sum(t.filter((pl.col("PORTAL") == "MYNTRA SJIT") & pl.col("IRN").is_null()).height for t in m.transfers)
    if without:
        m.notes.append(f"SJIT: {without} transfer invoices have no IRN in Myntra's file; they are counted, check them on Myntra")


def _moves(df: "pl.DataFrame", source: str, to: "pl.Expr", what: str, wh: "pl.Expr", to_wh: "pl.Expr", tax: "pl.Expr") -> "pl.DataFrame":
    import polars as pl
    value = _n("list_price")
    df = df.select(pl.lit("MYNTRA SJIT").alias("PORTAL"), pl.col(source).alias("FROM"), to.alias("TO"), pl.lit(what).alias("TYPE"), value.alias("TAXABLE"),
                   tax.alias("tax"), pl.col("invoice_number").alias("INVOICE"), pl.col("day").dt.date().alias("DATE"), wh.alias("FROM WH"), to_wh.alias("TO WH"),
                   pl.col("irn").alias("IRN"))
    return df.group_by("INVOICE", "FROM", "TO", maintain_order=True).agg(
        pl.col("PORTAL", "TYPE", "DATE", "FROM WH", "TO WH").first(), pl.col("IRN").drop_nulls().first(), pl.len().cast(pl.Float64).alias("QTY"),
        pl.col("TAXABLE").sum(), pl.col("tax").sum().round(2).alias("IGST")).with_columns(
        pl.when(pl.col("TAXABLE") > 0).then((pl.col("IGST") / pl.col("TAXABLE") * 100).round(0)).otherwise(0.0).alias("RATE"),
        pl.lit(0.0).alias("CGST"), pl.lit(0.0).alias("SGST")).sort("DATE", "INVOICE").select(MOVE)


def read_month(month: date, tables: list[Table], sjit_made: date | None, accounts: list[str] | None = None) -> Month:
    """Every portal's part of the month from the tables of all its files."""
    m = Month(month)
    flipkart(m, tables)
    myntra(m, tables, accounts or list(ACCOUNTS))
    ajio(m, tables)
    meesho(m, tables)
    nykaa(m, tables)
    amazon(m, tables)
    snapdeal(m, tables)
    sjit(m, tables, sjit_made)
    return m
