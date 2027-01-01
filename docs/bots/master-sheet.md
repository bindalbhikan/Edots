# MasterSheet — `python run.py master-sheet`

**When**: 1:00 AM daily (owner, 24 Nov 2026; the worker's cron `30 19 * * *` UTC, `SCHEDULE` in `worker/src/worker.js`,
since 25 Nov 2026). On demand: `/mastersheet`, the 📋 MasterSheet button (All channels menu), or the `master-sheet.yml`
workflow by hand (`no_upload=1` = a test run, the sheet only in the run's artifact).

**Result**: `AGENT WORK/MASTER SHEET/MasterSheet.xlsx` (by name, `workings/core/master_sheet.py`), the one SKU master
every working reads (business report, return analysis, Myntra colour grouping, Myntra zero TD's brand / SKU) and the
chat agent answers from (`sku_lookup`, `master_sheet_query` in `workings/agent_tools.py`; owner, 25 Nov 2026: the one
central SKU master); the old copies in BUSINESS REPORTING and RETURN ANALYSIS/Supporting are no longer read. Sheet tabs in capitals (owner, 24 Nov 2026): MASTER DATA
(was MasterData; PORTAL COMBINED removed on 3 Dec 2026, owner), then the owner's MASTER SKU, FABRIC CODE, LAUNCH DATE & SIZE COUNT; the readers find a sheet whatever its case (`master_sheet.sheet_of`).

* **The owner's OMSGuru mapping tool, same to same** (owner, 26 Nov 2026: "humari mastersheet wrong update ho rahi he
  ... ye old tool he same to same use kar lo"): `master_sheet/legacy.py` is
  `G:/My Drive/BINDAL EXPORTS/OMSGURU MAPPING/update_master.py` line for line (from its first constant on, not one
  line added; only its writer, `master.db` and command line left out). Its Excel reading goes through
  `master_sheet/xlcompat.py` (python-calamine giving the values openpyxl / xlrd gave), so no openpyxl / xlrd. Checked
  on 26 Nov 2026 inputs: the same 167,079 MASTER DATA rows and 92,692 PORTAL COMBINED rows as the old tool, cell
  for cell, and every count it prints (81 s against its 4 min).
* Its **input/** folder = every file in `AGENT WORK/MASTER SHEET/PORTAL SHEET` (the owner's portal exports, told
  apart by their header row: Myntra listing / style, AJIO-INV-<brand>, Flipkart, Amazon, Meesho, Nykaa, Snapdeal ...)
  + OMSGuru's channel listing mapping export, pulled fresh each run. Its **supporting/** files = the owner's sheets
  in the workbook: MASTER SKU (= Final Sku Sheet; MASTER SKU / MASTER STYLE CODE read as FINAL SIZE SKU / FINAL MY
  SKU), FABRIC CODE (a code merged over a SKU group counts for every row), LAUNCH DATE & SIZE COUNT (SKU + DATE).
* What the tool does, unchanged: new OMSGuru listings appended with MY SKU / SIZE SKU from the seller SKU (colour
  never in a SKU, it goes to COLOR), listings only on a portal file added, `Product SkuCode (Reference Only)` a copy
  of OMSGuru's, MY SKU / SIZE SKU re-synced, blank portal ids / COLOR / dates filled, MASTER SKU / MASTER STYLE CODE
  from MASTER SKU, DESIGN-NO from FABRIC CODE (then every size and listing of a MASTER STYLE CODE carries the style's one code, owner 12 Dec 2026: a blank takes it, a style with two codes is left and named in Telegram, `same_design`), a blank LAUNCH DATE from LAUNCH DATE; no row is ever deleted.
* **The one rule on top** (owner): a listing in OMSGuru's export stays in MASTER DATA, also one the tool used to park
  in `output/new_unmapped_listings.xlsx` for having no sized SKU (944 on 26 Nov 2026); a listing OMSGuru does not
  carry (found as the tool finds it: Channel Name + Channel Listing Id, else + Channel Listing SKU Code) is kept and
  marked in **REMARK** (UNMAPPED / UNMANAGED / INACTIVE, see REMARK below). Nothing else: no brand guessing, INFERRED BRAND, NEED DATA,
  UNMAPPED / REMOVED LISTINGS sheets any more.
* Sheets: MASTER DATA (the tool's 21 columns, FINAL SKU / FINAL MY SKU under the owner's names MASTER SKU / MASTER
  STYLE CODE, + COST, REMARK, STATUS, SIZE) **in the owner's column order** (3 Dec 2026): a run reads the columns by name and
  writes them back in the order the sheet has, so move them in MasterSheet.xlsx and it stays (`column_order`; a column the run does not
  know is named in Telegram and not kept). Then the owner's sheets cell for cell with
  their merged cells (`core/xlsx.write_sheets(merges=...)`; until 26 Nov 2026 the rewrite flattened FABRIC CODE's 71
  merges and 194 SKUs lost their fabric code: restored from the owner's 24 Nov version). Header row Accent2, frozen,
  filtered; days as mm-dd-yy as the tool wrote them. The workbook is written anew and replaces the same Drive file
  (Drive keeps the old versions); the run downloads it with edit access and refuses to overwrite a file changed on
  Drive while it ran (`DriveFile.download(need_edit=True)` / `upload`).
* Readers use MASTER DATA (`core/master_sheet.read`; older files' UNMAPPED / REMOVED LISTINGS still read).
* Test runs: `--no-upload` (Drive file, nothing saved), `--file <xlsx>`, `--base <xlsx>` (MASTER DATA from another
  workbook, e.g. the old tool's MasterSheet.xlsx), `--inputs <folder>` (a local input/ instead of PORTAL SHEET + OMSGuru).
* **No sheet on a guess**: OMSGuru's export failing, empty, or giving fewer listings than `MASTER_SHEET_MIN_SHARE`
  (0.7) of the sheet's rows fails the run with nothing written. A PORTAL SHEET file not read is named in Telegram.
* 27 Nov 2026: put back on the old tool's MasterSheet (its 26 Nov 12:17 run, 167,079 rows) as the base; the bot's
  own 24-26 Nov rebuilds (184,973 rows with REMOVED LISTINGS folded in, guessed brands) were the wrong updates.
  First run on it (27 Nov, live): 168,127 listings (104 new, 944 without a sized SKU), OMSGuru 138,997, UNMAPPED
  27,951. FLIPKART-ARCHIVE.xls, SNAPDEAL-CATALOG.xlsx and MEESHO-EXPORT were copied from the tool's input/ to
  PORTAL SHEET (the tool read them, PORTAL SHEET did not have them). OMSGuru's export needs a warehouse chosen first.
* 28 Nov 2026: the owner renamed the MASTER SKU sheet's columns (SIZE SKU / MY SKU / MASTER STYLE CODE are now NEW SKU /
  NEW STYLE / MASTER STYLE, plus two SIZE columns), and every run from 29 Nov to 3 Dec failed with "Final Sku Sheet.xlsx
  is missing column(s)". Both sets of names are read now (`SUPPORTING` in `pipeline.py`); the sheet itself is kept as is.
* **REMARK** (owner, 3 Dec 2026), for a listing OMSGuru's export does not carry under its channel: blank when it has the
  same listing id under another channel of that portal (not a disabled one), `UNMANAGED` when it is on OMSGuru's UnManaged
  tab (linked to a SKU, inventory not managed; the export leaves these out, `OmsGuruClient.unmanaged_listings`), `INACTIVE` when the portal's files have it
  only as not live (or no file has it and its OMSGuru SKU says DELIST), else `UNMAPPED` = still to be mapped in OMSGuru.
* **Channels Disabled in OMSGuru** (Ajio, LimeRoad, Snapdeal, Amazon Direct Fulfillment on 3 Dec 2026, read each run from
  its channel list): their listings are not added; rows already in the sheet stay. An empty channel list fails the run.
  In any other channel a row deleted by hand comes back while OMSGuru or a PORTAL SHEET file carries it.
* **Fresh portal files** (owner, 3 Dec 2026; `master_sheet/portal_files.py`), read each run and **saved in PORTAL SHEET**:
  * Flipkart's listings of every state: `FLIPKART-LISTINGS.xlsx` (read instead of the owner's FLIPKART-ACTIVE / -ARCHIVE .xls).
  * AJIO's own inventory Excel of each brand, with both stores' stock: `AJIO-INV-<BRAND>.xlsx`, replaced
    (`AjioClient.inventory_exports`; one made within the hour is taken). Active listings it leaves out (64 of LEIA, all FSH- SKUs)
    go into `AJIO-LISTING-<BRAND>.xlsx`, without stock.
  * Each Myntra account's listings report of today or yesterday: `MYNTRA-LISTING-<ACCOUNT>.csv`, replaced
    (`core/myntra_listings.py`, the job the 9 AM reports batch makes; never asked for here).
  * One that fails or is incomplete leaves the copy in PORTAL SHEET in use, named in Telegram. A test run saves none.
  * Each Myntra account's style list (its COLOR): `MYNTRA-STYLE-<ACCOUNT>.csv`, replaced (`MyntraPortal.style_list`: today's, else
    a new one is generated).
  * Still the owner's files, put there by hand: Amazon, Meesho, Nykaa, Cocoblu, Snapdeal.
* **AJIO's Brand** (owner, 3 Dec 2026): the brand whose AJIO file has the listing's JioCode, over whatever Brand the row had
  (the tool only knows an SKU prefix there). On 3 Dec AJIO's own brand and the owner's file names agreed on all 15,953 SKUs.
* **No brand prefix in MY SKU / SIZE SKU / MASTER SKU / MASTER STYLE CODE** (owner, 3 Dec 2026): MASTER SKU and MASTER STYLE
  CODE come from the MASTER SKU sheet; a SKU not in it is the seller SKU without its prefix (FSH-, LIA-, FYR- ...). The tool did
  not know the prefixes with a number (FYR1-, MUR2-, FSH2-: 735 AJIO rows), `APPROVED_PREFIXES` in `pipeline.py` adds them;
  since 31 Dec 2026 also COR- (Myntra EXIM, 78 rows) and MURC- (MURCC- typed short, Myntra FMCC, 4 rows).
  **A prefix is added only after the owner approves it**: each run looks for new ones (`new_prefixes`: the SKU without
  it is in use, or is what OMSGuru has the listing mapped to) and asks in Telegram.
  Kept as the tool has it: a prefix before a bare number (SER-4-1-L), where only a number would be left.
* **One style, one MY SKU** (owner, 3 Dec 2026; `same_style`): MY SKU / SIZE SKU lose what is not part of the style, so they agree with
  MASTER STYLE CODE / MASTER SKU: NEW (BT-NEW-M -> BT-1-M), a size written twice (KU-1-XS-L -> KU-1-L), JUMP- for JUMPSUIT-, and the
  owner-approved `SAME_STYLE` list (BT-2-LACE, A-COORD-PA-1, DRESS-WH-B, LF-1 = FS-1, three supplier codes AY-SS25-... / SS24-... = the owner's
  TOP-BA-A58, SHIRT-AA-A59, TOP-BB-A57). Left as it is: any other style the MASTER SKU sheet lists itself, and one whose MASTER
  STYLE CODE is another code.
* **COORD-R1-N5 is the right SKU** (owner, 31 Dec 2026), COORD-R-1-N5 the wrong spelling of it (`RESPELLED`): its rows are renamed, and the
  status and size the Google Sheet has under the wrong one still count. OMSGuru itself keeps both spellings.
* **PORTAL LISTING DATE is Myntra's on every portal** (owner, 31 Dec 2026): the day the MASTER SKU was first catalogued on any Myntra account,
  else its MASTER STYLE CODE's. A style not on Myntra stays blank, but the RD-KNT- styles (not sold there) take their LAUNCH DATE until
  Myntra has one (`LAUNCH_DATED`, `launch_dated`).
* **FIRST INWARD DATE** (owner, 31 Dec 2026; right of PORTAL LISTING DATE; `master_sheet/first_inward.py`): the first day any size of the row's
  MASTER STYLE CODE got stock in OMSGuru, the same on every size and portal. Virtual Stock counts as stock; returns, cancellations, refolds,
  picklists, orders and warehouse transfers do not. SKUs of the log with a brand prefix (DB-WU-1-M51-XL) count for their style.
  * Source: OMSGuru's stock log, oldest first, a SKU done with its first date: the monthly Archive Logs (Apr 2023 on), then exports of the newer
    days per warehouse. `AGENT WORK/MASTER SHEET/FIRST INWARD STOCK.xlsx` keeps the dates, the archive files read and the day each warehouse is read to, so a run
    reads only the days since (2 minutes an export; none is started after 35 minutes, what is left is named in Telegram and read the next night). A log that fails keeps the dates.
  * Limits of OMSGuru's log: it starts on 13 Apr 2023 (a style older than that shows a day of Apr to Jun 2023, when its stock was first entered),
    and Mar, May, Jun, Aug, Sep 2025 are not in the archive (a style first stocked then shows its next entry). On 1 Dec 2025 Warehouse 4
    was set up with 1 piece on each of 9,812 SKUs, taken off 7 minutes later (`SET_UP`): 01-12-2025 is the date of a style only
    when the log has no other stock for it (owner, 1 Jan 2027; 337 styles then).
  * A style the log does not have takes the date of the style OMSGuru has its listings mapped to (COORD-CG-1-P1, a listing of
    COORD-CG-1-P17). OMSGuru never had stock of it (its log shows only listing
    changes with quantity 0): its LAUNCH DATE until the first stock comes (owner, 1 Jan 2027; `pipeline.launch_inward`; 12 styles then;
    not in `FIRST INWARD STOCK.xlsx`, Telegram counts them). Blank: no stock and no LAUNCH DATE.
* **Dates and numbers** (owner, 1 Jan 2027), on every sheet of the workbook: a date is a real date shown dd-mm-yyyy, a number is a
  number (also the ids: Channel Listing SKU Code, Myntra, Meesho), so no cell has Excel's green triangle. A code a number cell would
  change (a leading zero, over 15 digits) stays text (`write_sheets(numbers=True)`).
* **A row whose seller SKU gives no SKU** (Cocoblu's are ASINs; owner, 3 Dec 2026) takes the SKU OMSGuru has it mapped to, when
  that is a sized SKU of a style in use (`fill_from_omsguru`); one on a dummy SKU (OUT OF STOCK, OOS NEW) stays blank.
* **COST** (owner, 3 Dec 2026; `master_sheet/cost_sheet.py`): FINAL COST of the row's MASTER STYLE CODE in
  the owner's merged cost sheet (`final_single_sheet.xlsx`), found by its Drive id (secret `COST_SHEET_ID`), so moving or renaming
  it changes nothing; a new file in its place needs the new id. No cost there: blank, never 0. Not readable: the costs already
  in the sheet are kept, and Telegram says so. Telegram names the ACTIVE styles without a cost.
* **ACTIVE INACTIVE SHEET** (the owner's Google Sheet, secret `STATUS_SHEET_ID`, read only; owner, 3 Dec 2026;
  `master_sheet/status_sheet.py`), read each run:
  * its FABRIC CODE tab is the workbook's FABRIC CODE sheet: **edit the codes in Google, not in MasterSheet.xlsx**. A SKU only the
    workbook had keeps its code at the end of the sheet (19 on 3 Dec).
  * its SIMILER tab is the workbook's MASTER SKU sheet (owner, 3 Dec 2026), replaced as it is: **edit it in Google, not in
    MasterSheet.xlsx**. A row with one of its four SKUs missing is not used, and Telegram says how many.
  * its ACTIVE / INACTIVE / PERMANENT INACTIVE tabs give **STATUS**: of the MY SKU, else of the MASTER
    STYLE CODE; blank when in none. A SKU in two tabs takes the first of these and is named in Telegram. REMARK is something
    else (the listing in OMSGuru / on the portal).
  * its SIZES tab gives **SIZE** (owner, 12 Dec 2026), the style's sizes as `XS,S,M,L,XL`, after STATUS in a new sheet: each
    SIZE column with the style column on its left (SKU / SIZE, then RELIST SKU WITH DIFF SIZE / SIZE, which wins), of the MY SKU,
    else of the MASTER STYLE CODE. A style not there takes the workbook's LAUNCH DATE & SIZE COUNT sizes (the default); blank
    when in neither. Telegram counts the rows from each. No SIZES tab (an older copy): LAUNCH DATE & SIZE COUNT only, and said so.
  * a copy is kept as `AGENT WORK/MASTER SHEET/ACTIVE INACTIVE SHEET.xlsx`: used, and said so, when Google or a tab cannot be
    read, or when the sheet holds under 70% of the codes, statuses or SIMILER rows it had and was changed within the hour (a tab cleared to paste
    a new list). A smaller list left for over an hour counts as meant.
