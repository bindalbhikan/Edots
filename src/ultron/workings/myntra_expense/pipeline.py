"""Myntra monthly expense (owner, 11 Dec 2026): on the 7th, every invoice, credit note and debit note Myntra issued
to each seller account in the month before, as one merged PDF per account in AGENT WORK/MYNTRA/MYNTRA EXPENSE,
beside the year's summary workbook MYNTRA EXPENSE <year>.xlsx.

Source: the partner portal's Reports > Invoicer (`/report/invoicing/getInvoice/`, no sub type filter, so the return
pickup invoices are in too) and each document's PDF (`getDownloadableLinkForInvoice`), on each account's saved portal
login (`portals/myntra.py` `ACCOUNTS`). A document counts in the month of its invoiceDate. Amounts are the portal's
totalAmount (with GST); the taxable value and GST are read from the PDF's Total line and kept only when its total is
the portal's. Invoices, debit notes and return pickup invoices add to the expense, credit notes take away. An account
whose login or invoice list fails is named and its rows of that month are left as they were, never shown as 0.
"""
from __future__ import annotations

import argparse
import logging
import re
from collections import defaultdict
from datetime import date, timedelta
from pathlib import Path

from ..core import clients, dashboard, myntra_shadow, telegram
from ..core.app import run_bot
from ..core.config import output_dir
from ..core.xlsx import ACCENT2_HEADER, write_sheets
from ..portals import myntra as mp

log = logging.getLogger("bindal.myntra_expense")
BOT = "myntra-expense"

FOLDER = ("MYNTRA", "MYNTRA EXPENSE")   # a portal's working in its folder (owner, 11 Dec 2026)
XLSX = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
# documentType -> (DOCUMENT in the sheet, sign in the expense). DOCUMENT is only INVOICE / DEBIT NOTE / CREDIT NOTE
# (owner, 12 Dec 2026): a return pickup invoice is an INVOICE (its SERVICE says RVP); a type not here is left out of
# the sheet and the PDF, and named
DOCUMENTS = {"marketPlaceSellerInvoice": ("INVOICE", 1), "rvpSellerInvoice": ("INVOICE", 1),
             "marketPlaceSellerCommercialDN": ("DEBIT NOTE", 1), "marketPlaceSellerCreditNote": ("CREDIT NOTE", -1)}
ORDER = list(DOCUMENTS)
KINDS = {name for name, _ in DOCUMENTS.values()}
DOC_COLS = ["ACCOUNT", "MONTH", "INVOICE DATE", "INVOICE NO", "DOCUMENT", "SERVICE", "SUB TYPE", "ORIGINAL INVOICE",
            "TAXABLE", "GST", "TOTAL", "PORTAL AMOUNT", "EXPENSE", "EXPENSE TAXABLE", "EXPENSE GST", "PDF"]
NUMBER = re.compile(r"Rs\s*(-?[\d,]+\.\d+)")


def last_month(today: date) -> tuple[date, date]:
    end = today.replace(day=1) - timedelta(days=1)
    return end.replace(day=1), end


def month_range(month: str) -> tuple[date, date]:
    start = date.fromisoformat(f"{month}-01")
    return start, (start.replace(day=28) + timedelta(days=4)).replace(day=1) - timedelta(days=1)


def months_of(spec: str, today: date) -> list[str]:
    """'' -> the month before today; '2026-11' or '2026-04:2026-11' (a range) or '2026-09,2026-11'."""
    if not spec:
        return [f"{last_month(today)[0]:%Y-%m}"]
    out: list[str] = []
    for part in spec.split(","):
        first, _, last = part.strip().partition(":")
        m = date.fromisoformat(f"{first}-01")
        stop = date.fromisoformat(f"{last or first}-01")
        while m <= stop:
            out.append(f"{m:%Y-%m}")
            m = (m.replace(day=28) + timedelta(days=4)).replace(day=1)
    return sorted(set(out))


def pdf_text(data: bytes) -> str:
    import pypdfium2 as pdfium
    pdf = pdfium.PdfDocument(data)
    try:
        return "\n".join(pdf[i].get_textpage().get_text_range() for i in range(len(pdf)))
    finally:
        pdf.close()


def pdf_amounts(text: str) -> tuple[float, float, float] | None:
    """(taxable, GST, total) from the PDF's Total line (Qty, Rs Unit Price, Rs Base Price, Rs IGST, Rs CGST, Rs SGST,
    Rs Total), or None when the line is not there or taxable + GST is not its total (a rounding paisa allowed). The
    return pickup invoices (Flipkart) leave the IGST cell an unfilled template: that cell has no number."""
    at = text.rfind("\nTotal ")
    if at < 0:
        return None
    nums = [float(n.replace(",", "")) for n in NUMBER.findall(text[at:].split("Amount in Words")[0])]
    if len(nums) < 4:
        return None
    taxable, gst, total = nums[1], sum(nums[2:-1]), nums[-1]
    if abs(taxable + gst - total) > 0.05:
        return None
    return round(taxable, 2), round(gst, 2), round(total, 2)


def doc_row(account: str, month: str, inv: dict, pdf_name: str, amounts: tuple[float, float, float] | None,
            checks: list[str]) -> dict:
    """One document. Its amounts are the PDF's own (the legal document); the portal's totalAmount is kept beside
    them and a difference is named (11 Dec 2026: the FM reimbursement credit notes' portal amount is their value
    before GST). A PDF not read: the portal's amount, taxable / GST empty, named."""
    name, sign = DOCUMENTS[inv["documentType"]]
    portal = round(float(inv["totalAmount"]), 2)
    taxable, gst, total = amounts if amounts else (None, None, portal)
    if amounts and abs(total - portal) > 0.05:
        checks.append(f"{account} {inv['invoiceNumber']}: portal amount {portal:,.2f}, PDF total {total:,.2f} "
                      f"(PDF used)")
    signed = (lambda v: None if v is None or not sign else round(v * sign, 2))
    return {"ACCOUNT": account, "MONTH": month, "INVOICE DATE": date.fromisoformat(inv["invoiceDate"][:10]),
            "INVOICE NO": inv["invoiceNumber"], "DOCUMENT": name, "SERVICE": inv.get("serviceType") or "",
            "SUB TYPE": inv.get("invoiceSubType") or "", "ORIGINAL INVOICE": inv.get("originalInvoiceNumber") or "",
            "TAXABLE": taxable, "GST": gst, "TOTAL": total, "PORTAL AMOUNT": portal,
            "EXPENSE": signed(total), "EXPENSE TAXABLE": signed(taxable), "EXPENSE GST": signed(gst), "PDF": pdf_name}


def _sort_key(inv: dict):
    t = inv["documentType"]
    return (ORDER.index(t) if t in ORDER else len(ORDER), inv["invoiceDate"], inv["invoiceNumber"])


def unique(docs: list[dict], account: str, checks: list[str]) -> list[dict]:
    """Each invoice number once (owner, 12 Dec 2026: no invoice twice in the PDF): the portal's pages can repeat a
    document when its list shifts between page reads; a repeat is dropped and named."""
    seen: set[str] = set()
    out = []
    for d in docs:
        if d["invoiceNumber"] in seen:
            checks.append(f"{account} {d['invoiceNumber']}: the portal listed it twice - taken once")
            continue
        seen.add(d["invoiceNumber"])
        out.append(d)
    return out


def read_account(account: str, month: str, out_dir: Path, checks: list[str]) -> tuple[list[dict], Path | None]:
    """The month's document rows of one account and its merged PDF (None when it has no document)."""
    import pypdfium2 as pdfium

    from ultron.core.retry import retry_call
    start, end = month_range(month)
    portal = clients.myntra(account)
    try:
        listed = portal.invoices(start, end)
        rec = myntra_shadow.rec(BOT)   # Rust shadow (rust/docs/myntra.md): the portal's list and each PDF's text
        rec.add("listed", [account, month, listed])
        docs = unique([d for d in listed if d["invoiceDate"][:7] == month], account, checks)
        docs.sort(key=_sort_key)
        pdf_name = f"MYNTRA EXPENSE {account} {start:%b-%y}".upper() + ".pdf"
        merged = pdfium.PdfDocument.new()
        rows = []
        for inv in docs:
            no = inv["invoiceNumber"]
            if inv["documentType"] not in DOCUMENTS:
                checks.append(f"{account} {no}: new document type {inv['documentType']} - left out")
                continue
            amounts = None
            if inv.get("isInvoicePdfAvailable") is False:
                checks.append(f"{account} {no}: the portal has no PDF of it")
            else:
                data = retry_call(lambda no=no: portal.invoice_pdf(no), tries=3, wait=lambda n: 10 * n,
                                  on=(RuntimeError, OSError), log=log, what=f"Myntra invoice PDF {no}")
                src = pdfium.PdfDocument(data)
                merged.import_pages(src)
                src.close()
                text = pdf_text(data)
                rec.add("pdf_text", [account, month, no, text])
                amounts = pdf_amounts(text)
                if amounts is None:
                    checks.append(f"{account} {no}: amounts not read from its PDF - portal amount, taxable / GST empty")
            rows.append(doc_row(account, month, inv, pdf_name if inv.get("isInvoicePdfAvailable") is not False else "",
                                amounts, checks))
        path = None
        if len(merged):
            path = out_dir / pdf_name
            merged.save(str(path))
        merged.close()
        return rows, path
    finally:
        clients.myntra_done(portal, account)


def summary_rows(docs: list[dict]) -> tuple[list[str], list[list]]:
    """Per month and account, the expense per service (credit notes taken away), then the totals; every month's
    all-account row and the year's total row."""
    services = sorted({d["SERVICE"] or "OTHER" for d in docs if d["EXPENSE"] is not None})
    headers = ["MONTH", "ACCOUNT", *services, "TOTAL EXPENSE", "TAXABLE", "GST", "DOCUMENTS"]
    groups: dict[tuple[str, str], list[dict]] = defaultdict(list)
    for d in docs:
        groups[(d["MONTH"], d["ACCOUNT"])].append(d)
        groups[(d["MONTH"], "ALL")].append(d)
        groups[("YEAR", "ALL")].append(d)

    def line(month, account, ds):
        by = defaultdict(float)
        for d in ds:
            if d["EXPENSE"] is not None:
                by[d["SERVICE"] or "OTHER"] += d["EXPENSE"]
        tax = [d["EXPENSE TAXABLE"] for d in ds if d["EXPENSE"] is not None]
        gst = [d["EXPENSE GST"] for d in ds if d["EXPENSE"] is not None]
        full = all(v is not None for v in tax)   # a part missing: the column is left empty, never a short sum
        return [month, account, *[round(by[s], 2) if s in by else None for s in services],
                round(sum(by.values()), 2), round(sum(tax), 2) if full else None,
                round(sum(gst), 2) if full else None, len(ds)]

    accounts = [a for a in mp.SELLERS if any(d["ACCOUNT"] == a for d in docs)]
    rows = []
    for month in sorted({d["MONTH"] for d in docs}):
        for acc in accounts:
            if (month, acc) in groups:
                rows.append(line(month, acc, groups[(month, acc)]))
        rows.append(line(month, "ALL", groups[(month, "ALL")]))
    if docs:
        rows.append(line("YEAR", "ALL", groups[("YEAR", "ALL")]))
    return headers, rows


def read_year(path: Path | None) -> list[dict]:
    """The DOCUMENTS rows of the year's workbook as written before (none when there is no workbook yet)."""
    if not path or not path.exists():
        return []
    import polars as pl
    df = pl.read_excel(path, sheet_name="DOCUMENTS", engine="calamine", raise_if_empty=False)
    out = []
    for r in df.to_dicts():
        r = {c: r.get(c) for c in DOC_COLS}
        r["INVOICE DATE"] = r["INVOICE DATE"] if isinstance(r["INVOICE DATE"], date) else \
            date.fromisoformat(str(r["INVOICE DATE"])[:10])
        for c in ("ACCOUNT", "MONTH", "INVOICE NO", "DOCUMENT", "SERVICE", "SUB TYPE", "ORIGINAL INVOICE", "PDF"):
            r[c] = "" if r[c] is None else str(r[c])
        if r["DOCUMENT"] == "RETURN PICKUP INVOICE":   # rows written before 12 Dec 2026
            r["DOCUMENT"] = "INVOICE"
        if r["DOCUMENT"] not in KINDS:   # the receipt / refund vouchers written before 12 Dec 2026: not documents
            continue
        out.append(r)
    return out


def write_year(path: Path, docs: list[dict]) -> Path:
    docs = sorted(docs, key=lambda d: (d["MONTH"], list(mp.SELLERS).index(d["ACCOUNT"]) if d["ACCOUNT"] in mp.SELLERS
                                       else 99, d["INVOICE DATE"], d["INVOICE NO"]))
    head, rows = summary_rows(docs)
    myntra_shadow.rec(BOT).add("written", [path.name, docs, head, rows])
    return write_sheets(path, {"SUMMARY": (head, rows), "DOCUMENTS": (DOC_COLS, [[d[c] for c in DOC_COLS] for d in docs])},
                        header_format=ACCENT2_HEADER, freeze=True, auto_width=True, autofilter=True)


def _rs(v: float) -> str:
    """₹ with Indian grouping: 12,35,291.89."""
    whole, paise = f"{abs(v):.2f}".split(".")
    head, tail = whole[:-3], whole[-3:]
    while len(head) > 2:
        tail, head = f"{head[-2:]},{tail}", head[:-2]
    return ("-" if v < 0 else "") + "₹" + (f"{head},{tail}" if head else tail) + "." + paise


def message(months: list[str], new: list[dict], failed: dict[str, str], checks: list[str], book: str) -> str:
    esc = telegram.esc
    lines = [f"🧾 <b>Myntra expense · {', '.join(date.fromisoformat(m + '-01').strftime('%b %Y') for m in months)}</b>",
             "<i>Myntra's invoices, debit notes and return pickup invoices less credit notes, with GST</i>", ""]
    by: dict[tuple[str, str], list[dict]] = defaultdict(list)
    for d in new:
        by[(d["MONTH"], d["ACCOUNT"])].append(d)
    for month in months:
        got = [k for k in by if k[0] == month]
        if len(months) > 1:
            lines.append(f"<b>{date.fromisoformat(month + '-01'):%b %Y}</b>")
        for _, acc in sorted(got, key=lambda k: list(mp.SELLERS).index(k[1])):
            ds = by[(month, acc)]
            total = sum(d["EXPENSE"] or 0 for d in ds)
            lines.append(f"<b>{esc(acc)}</b>: <b>{_rs(total)}</b> · {len(ds)} documents")
        if got:
            lines.append(f"<b>All accounts: {_rs(sum(d['EXPENSE'] or 0 for d in new if d['MONTH'] == month))}</b>")
        lines.append("")
    lines.append(f"PDFs and <b>{esc(book)}</b> in AGENT WORK/MYNTRA/MYNTRA EXPENSE")
    if failed:
        lines += ["", "⚠️ <b>Not read (rows left as they were)</b>"]
        lines += [f"• {esc(a)}: {esc(e)[:160]}" for a, e in failed.items()]
    if checks:
        lines += ["", "ℹ️ " + "\n• ".join(esc(c) for c in checks[:15])]
    return "\n".join(lines)


def run(args) -> int:
    with myntra_shadow.recording(BOT) as rec:
        return _run(args, rec)


def _run(args, rec) -> int:
    today = date.fromisoformat(args.today) if args.today else date.today()
    months = months_of(args.months, today)
    out = output_dir("myntra_expense")
    checks: list[str] = []
    failed: dict[str, str] = {}
    new: list[dict] = []
    pdfs: dict[str, list[Path]] = defaultdict(list)   # year -> merged PDFs
    done: set[tuple[str, str]] = set()
    for month in months:
        for acc in mp.ACCOUNTS:
            before = len(checks)
            try:
                rows, pdf = read_account(acc, month, out, checks)
            except Exception as exc:  # noqa: BLE001 - one account failing is named; the others go on
                log.exception("%s %s invoices not read", acc, month)
                failed[f"{acc} {month}"] = str(exc)
                rec.add("read", [acc, month, before, len(checks), False])
                continue
            rec.add("read", [acc, month, before, len(checks), True])
            log.info("%s %s: %d documents", acc, month, len(rows))
            new += rows
            done.add((month, acc))
            if pdf:
                pdfs[month[:4]].append(pdf)
    folder = None
    if not args.no_upload:
        from ..core.drive import agent_folder
        folder = agent_folder(*FOLDER, create=True)
    books = []
    for year in sorted({m[:4] for m in months}):
        name = f"MYNTRA EXPENSE {year}.xlsx"
        path = out / name
        old = folder.download(name, path) if folder else (path if path.exists() else None)
        keep = [d for d in read_year(old) if (d["MONTH"], d["ACCOUNT"]) not in done]
        write_year(path, keep + [d for d in new if d["MONTH"][:4] == year])
        rec.add("years", [year, keep])
        books.append(path)
        if folder:
            for pdf in pdfs[year]:   # beside the workbook, no year folder (owner, 11 Dec 2026)
                folder.put(pdf, "application/pdf")
            folder.put(path, XLSX)
    text = message(months, new, failed, checks, ", ".join(b.name for b in books))
    rec.put("today", today)
    rec.put("spec", args.months)
    rec.put("months", months)
    rec.put("accounts", list(mp.ACCOUNTS))
    rec.put("sellers", list(mp.SELLERS))
    rec.put("new", new)
    rec.put("failed", [[k, v] for k, v in failed.items()])
    rec.put("checks", checks)
    rec.put("books", [b.name for b in books])
    rec.put("text", text)
    if args.no_telegram:
        print(text)
    else:
        telegram.send(text)
        for b in books:
            telegram.send_document(b, f"<b>{b.name}</b>")
        dashboard.publish("myntra_expense", {
            "months": months, "failed": failed, "checks": checks[:30],
            "accounts": {f"{m} {a}": round(sum(d["EXPENSE"] or 0 for d in new if (d["MONTH"], d["ACCOUNT"]) == (m, a)), 2)
                         for m, a in sorted(done)}})
    return 0 if done and not failed else 1


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--today", default="", help="YYYY-MM-DD: read the month before this day (default today)")
    p.add_argument("--months", default="", help="YYYY-MM, a range YYYY-MM:YYYY-MM or a list (default: last month)")
    p.add_argument("--no-upload", action="store_true", help="keep the PDFs and the workbook in output/myntra_expense")
    return run_bot("Myntra monthly expense", p, run, argv, key="myntra_expense")


if __name__ == "__main__":
    raise SystemExit(main())
