# Myntra listing sheets - `python run.py myntra-listing`

**When**: by hand only: Menu > Myntra > Listing sheets, `/mylisting`, the dashboard, or the workflow `myntra-listing.yml` (inputs `upload`, `account`, `limit`).

**What it does** (owner, 31 Dec 2026)

* Without `--upload` it only reads: every listing sheet (Myntra calls it a lot) uploaded on each account in the last 30 days, done /
  in progress / failed and why in Myntra's words, and a check of the filled sheets waiting on Drive.
* With `--upload` it sends the waiting sheets that pass the check, each to the account of its folder. `--account EXIM` = one account,
  `--limit 1` = one sheet as a test. It always asks first (Telegram, dashboard, agent).

**Drive** `AGENT WORK/MYNTRA/LISTING UPLOAD/`

* `<ACCOUNT>/*.xlsx`: put the filled sheet here (MAIN, DBCC, FMCC, EXIM). Myntra's own template for the article type, one brand a file.
* `LISTING STATUS.xlsx`: LOTS (every sheet on the portal), UPLOADS (what this bot sent; the FILE MARK is how it knows a file was sent).

**The check before sending**: the template's data sheet is named after an article type Myntra has; headings `styleGroupId`, `vendorSkuCode`,
`brand`; at least one style; no empty style group or SKU; no SKU twice; one brand, and one this account may list. Images, attributes and
duplicates of an older listing are checked by Myntra itself, and the next `/mylisting` shows the result.

**Rules**

* The same file is never sent twice, whatever its name; a corrected file is a new file. A file Myntra may or may not have taken (no
  answer) is written as NOT SURE and not sent again: look on the portal first.
* What was sent is saved on Drive right after each account. If `LISTING STATUS.xlsx` has no UPLOADS sheet, nothing is sent.
* A lot counts as failed also when only some of its styles failed. An account that cannot be read is named, never shown as 0.
* The studio sent is the one of the account's newest sheet (`other_studios` when there is none).

**Code**: `workings/myntra_listing/` (`portal.py` the calls, `sheet.py` the check, `pipeline.py` the run). Calls: `docs/knowledge/myntra-partner.md`.
