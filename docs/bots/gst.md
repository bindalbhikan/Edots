# GST, TCS and TDS file — `python run.py gst`

**When**: the 7th, 11 AM IST, for the month before, and again the 8th, 3:30 PM, with the files put on Drive since (owner, 24 Dec 2026: "make it
on the 7th, update it on the 8th after 3 PM"; `gst.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). The 7th says which
files are still to be downloaded; the 8th replaces the same workbook, before GSTR-1 is due on the 11th.
By hand: `/gst` or `/gst 2026-11` on Telegram, Reports > GST, TCS and TDS, or the workflow (`month`).

**Result** (owner, 24 Dec 2026: "a monthly summary per portal for your accountant", the format left to eDots): Drive
`AGENT WORK/GST REPORT/<YYYY>/GST REPORT <MON-YY>.xlsx`, and `... - BINDAL EXIM.xlsx` for the other company (its own GSTIN, Myntra only).
Both also go to Telegram; the figures are on Money > GST of the dashboard (key `gst`). It is a working paper: nothing is filed, no
portal is asked for anything, and the owner's own files are only read. `ACCOUNTING/GSTR REPORT/FINAL` (the hand-made reports) is never touched.

**Sheets**: `SUMMARY` (portal wise with a STATUS, GSTIN wise, stock transfers), `TCS TDS`, `NOTES`, then the sheets of the owner's hand-made
`GST REPORT <MONTH>.xlsx` with the same names and layout: `AZ_B2C`, `AZ_STOCK TRANSFER`, `FL B2B_xx`, `FL_xx`, `MYNTRA_xx`, `SJIT_xx`, `AJIO_SALE`,
`AJIO RETURN`, `MEESHO_...`, `NYKAA_...`, `SNAPDEAL_...`. Returns are below 0 on the Flipkart, Amazon and Snapdeal sheets and above 0 on the
others, as the owner keeps them; the summary always shows sale, return and net.

## Where the files come from (`sources.py`)

| Portal | File | From |
|---|---|---|
| Flipkart | Sales Report (its Sales Report and Cash Back Report sheets) | PORTAL REPORTS |
| AJIO | order reports of the month and the two before it, and the daily ones of the morning (an invoice of the last days of a month ships after the month's report is saved: 7 of Nov-26, found 25 Dec 2026); return (RTV) reports, monthly and the daily one of the morning; the SRM ledger | PORTAL REPORTS, AJIO/DAILY REPORTS |
| Myntra | GSTR Packed, RTO and RT of each account | by hand |
| Myntra | payment reports (for the TDS) | PORTAL REPORTS |
| Meesho | `tcs_sales`, `tcs_sales_return` (the zip as it is) | by hand |
| Nykaa | the 1 to 15 and the 16 to 31 files (xlsb) | by hand |
| Amazon | MTR B2C, and the stock transfer report | by hand |
| Snapdeal | GSTR workbook | by hand |
| SJIT | STN and RTV movement zips | by hand, `INPUT/SJIT` |

"By hand" = the owner's folder `ACCOUNTING/GSTR REPORT/INPUT/<MON-YY>` beside AGENT WORK (`NOV-26`; `JULY-26` is found too). The files keep any
name: `lines.py` knows a file by its columns, opens zips, and counts the same download put there twice once. A file of another month is
refused and named in `NOTES`, as is one nobody knows. Of the movement files the newest three days made after the 1st are read.

**A file that is not there** is named (STATUS, NOTES, Telegram, dashboard) and its portal has dashes, never 0. A portal with a part missing shows
what is there as NOT COMPLETE. The totals say that they are without it.

## How each portal is counted (`lines.py`; checked against the owner's hand-made reports of Sep, Oct and Nov 2026)

* **Flipkart**: `Sale` and `Return Cancellation` are sale, `Return` and `Cancellation` return, by the final invoice amount less tax. The Cash
  Back Report's credit notes add to the sale and its debit notes to the return, without pieces. The B2B lines are in `FL_xx` too:
  `FL B2B_xx` only lists them, so **they must not be added again**. A line without the customer's state goes by the billing state, the buyer's
  GSTIN, or our own state when it has CGST and SGST; one with IGST and none of these stays under `-` and its order is named in NOTES, since
  GSTR-1 needs a place of supply.
* **Myntra**: `base_value` (without the GTA fee). TCS is on `base_amount`, which holds the fee. The GSTR files' own TDS column says 1 %; the payouts
  keep 0.1 %, so the TDS is the payment reports' (forward less reverse).
* **AJIO**: AJIO buys the goods, so there is no TCS. Sale = every invoice dated in the month with `Shipped QTY` above 0, `Base Price` x shipped. Return = every
  credit note by its **generation date**, value less tax; a credit note often comes weeks after the return was created, so one return report
  misses many: the reports of three months and the daily one are read together, the newest line winning. Checked against the ledger
  (G4 = invoice less 0.1 % TDS, IC = credit note) and, when it is in the folder, the portal's GST report; differences are in NOTES.
* **Meesho**: both files as they are. **Nykaa**: only lines with TCS, above 0 sale and below 0 return. **Amazon**: `Shipment` sale, `Refund` return.
  **Snapdeal**: `Total_Suboders`, `Returns`, `TCS`, and the TDS lines of `Non Order Transactions`.
* **SJIT / Amazon stock transfers**: only between two different GSTINs of ours (inside one it is a delivery challan), by invoice date. Not a sale.

**Rates** (checked 24 Dec 2026): TCS under GST 0.5 % (0.25 + 0.25, or 0.5 IGST; CBIC notification 15/2024-Central Tax, from 10 July 2024). Income tax TDS
on e-commerce 0.1 % (Income-tax Act 2025 s. 393(1) table 8(v); s. 194-O until March 2026). The GST rate of a line is the portal's own.

**One company a workbook**: when the lines of a workbook have GSTINs of two PANs the run stops and writes nothing.

`--folder PATH` reads the files of a folder of this computer instead of Drive; with `--no-upload --no-telegram` the workbooks stay in `output/gst`.

**Open**: no API call for the hand-downloaded files is known yet (`docs/knowledge/myntra-partner.md`, `flipkart-seller.md`), so they are still
put in the folder by hand; the accountant's word on the format.
