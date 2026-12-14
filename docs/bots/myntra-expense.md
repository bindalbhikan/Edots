# Myntra monthly expense (`myntra-expense`)

**When**: 9 AM IST on the 7th of every month (`myntra-expense.yml`, started by the worker's cron, `SCHEDULE` in
`worker/src/worker.js`). On demand: `/myntraexp` (last month), `/myntraexp 2026-11`, `/myntraexp 2026-04:2026-11`
(a back-fill), or Telegram 📋 Menu > 🛍 Myntra > 🧾 Monthly expense.

Every invoice, credit note and debit note Myntra issued each seller account in the month before (owner, 11 Dec 2026).

* Source: partner portal Reports > Invoicer, `POST /report/invoicing/getInvoice/` with no sub type filter (so the
  return pickup invoices are in, which the portal's screen leaves out) and each document's PDF
  (`getDownloadableLinkForInvoice`), on each account's saved portal login (`portals/myntra.py` `ACCOUNTS`).
* A document counts in the month of its `invoiceDate`.
* **PDFs**: one merged PDF per account and month, `MYNTRA EXPENSE <ACCOUNT> <MON-YY>.pdf` (pypdfium2), in Drive
  `AGENT WORK/MYNTRA/MYNTRA EXPENSE` beside the workbook (no year folder, owner 11 Dec 2026), ordered invoices, return pickup invoices, debit notes, credit notes,
  then by date. An account with no document that month gets no PDF.
  Each invoice number is in the PDF and the sheet once (owner, 12 Dec 2026): one the portal lists twice is taken
  once and named. Checked on Nov 2026 (MAIN 44, DBCC 29, FMCC 13 documents): no repeats.
* **Workbook** `MYNTRA EXPENSE <year>.xlsx` in `AGENT WORK/MYNTRA/MYNTRA EXPENSE` (read and written anew each run; the
  months / accounts read replace their old rows, the rest are kept):
  * `SUMMARY`: per month and account, the expense per service type (`COMMISSION`, `LOGISTICS`, `RVP_LOGISTICS`,
    `MARKETING_DOMESTIC`, `LENDING_INCOME`, `FM_REIMBURSEMENT` ...), `TOTAL EXPENSE`, `TAXABLE`, `GST`,
    `DOCUMENTS`; an `ALL` row per month and a `YEAR` row.
  * `DOCUMENTS`: one row per document: account, month, date, number, document, service, sub type, original invoice,
    taxable, GST, total, portal amount, signed expense / taxable / GST, the PDF it is in. `DOCUMENT` is only
    `INVOICE`, `DEBIT NOTE` or `CREDIT NOTE` (owner, 12 Dec 2026): a return pickup invoice is an `INVOICE` (its
    `SERVICE` is `RVP_LOGISTICS`); older rows that said `RETURN PICKUP INVOICE` are rewritten so on the next run; the receipt / refund vouchers (`mpSellerReceiptVoucher`, `mpSellerRefundVoucher`, amount 0) an
    earlier back-fill wrote are dropped.
* **Signs**: invoices, return pickup invoices and commercial debit notes add to the expense, credit notes take away.
  A new document type is left out of the sheet and the PDF, and named.
* **Amounts** come from each PDF's Total line (taxable + GST = total checked). The portal's `totalAmount` is kept as
  `PORTAL AMOUNT`; a difference is named (the FM reimbursement credit notes' portal amount is the value before GST).
  A PDF not read: the portal's amount, taxable / GST empty, named; a month's TAXABLE / GST sum is then left empty.
* An account whose login or invoice list fails is named under "Not read" and its rows of that month stay as they
  were, never 0; the run then ends failed so the watcher sees it.
* Telegram: the total per account and month, the checks, and the workbook.
* Checked 11 Dec 2026 (Nov 2026, local run, no upload): MAIN 44 documents ₹7,51,945.88, DBCC 29 ₹3,24,892.98,
  FMCC 13 ₹22,895.92, EXIM none; every PDF's total read.
* Dashboard keys: `myntra_expense` (months, accounts, failed, checks), `run_myntra_expense`.
* **Rust shadow** (14 Dec 2026, `rust/docs/myntra.md`): the Rust port (`crates/ultron-myntra/src/expense.rs`) rebuilds the document rows from the portal's list and each PDF's text, the year's sheets and the message, compared cell by cell. It sends nothing and never fails the run; the
  public log shows counts only, the differences are in the encrypted output.
