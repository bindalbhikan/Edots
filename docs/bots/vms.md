# Myntra VMS — `python run.py vms`

**When**: 5:30 PM daily. On demand: `/vms`, `/vms FROM TO`, `/vms erp`, `/vmspic [last | YYYY-MM]` (VMS month sheet picture, sent once as a photo), `/vmspic erp [last | YYYY-MM]` (ERP VS VMS sheet picture). Menu > Myntra > VMS has a button for each.

**Result**: `AGENT WORK/DAILY REPORTING/VMS/MYNTRA ORDER ID WISE VMS.xlsx` (`VMS_DRIVE_FILE_ID`).

* Per SLA date and Myntra channel (`MYNTRA_CHANNELS`): ORDER COUNT = orders with an AWB, VMS COUNT =
  those whose Myntra AWB has a packing scan in VMS (`fkvms.synlabs.io`). For Shadowfax / Delhivery
  orders OMSGuru shows the courier AWB; the Myntra number is decoded from the shipping label barcode.
* **A new Myntra account maps itself** (owner, 3 Dec 2026; `channels` in `pipeline.py`): an active Myntra channel of OMSGuru with a login of
  its own gets its code from its name there (MYNTRA EXIM -> EXIM) and its columns before TOTAL in the month sheet; `MYNTRA_CHANNELS`
  only names the known ones. EXIM (64106) was counted as OTHER in ERP vs VMS, and not at all by SLA date, until then.
* **VMS scans are read to the last page** (`hasNext`): VMS sends `totalPages` 0 since Nov 2026 and only the newest 500 scans were
  read, so older packed orders showed as NO VMS. `/vms FROM TO` back-fills both parts (ERP vs VMS from FROM to today); November and
  December 2026 were written again on 3 Dec.
* **The last 7 days are counted anew by every run** (25 Dec 2026, `VMS_RECOUNT_DAYS`): a day's videos may come into VMS days later. Before,
  a day was counted on its own day and the next only, so 19 Dec stood at 5 of 316. The Telegram message still shows the last two days. The
  dashboard gets every order without a video of these days and their count (`no_vms_count`), and calls a day with no video at all "none in VMS yet".
* **No blank days** (owner, 8 Dec 2026): each run also counts again every day of this month and the last one, up to
  the last SLA date, that has a blank ORDER COUNT or VMS COUNT cell (a missed run, or a channel added mid-month such as
  EXIM): only the blank cells are written (`VmsWorkbook.blank_days`, `write_day(only_blank=True)`), so a day with no
  orders shows 0 and the numbers a day already has stay. Its NO VMS rows are not rewritten (only the report dates').
  The ERP VS VMS sheet shows 0 % (not a blank) on a day with no packed parcels.
* **ERP vs VMS**: parcels packed in the ERP (report 62, portal MYNTRA: its Order ID is the Myntra
  tracking number) yesterday and today (a back-fill: from its first day), with / without a VMS scan, per channel: sheets
  `ERP VS VMS MON-YY` and `ERP NO VMS` (who packed it). Only those two days are replaced. It uses no
  SLA date. The two parts do not stop each other: if the ERP part fails the VMS report still goes out
  with a note; if the SLA-date part fails, ERP vs VMS still goes out with a note, the month sheet stays
  as it was and the run counts as failed.
* The order list's SLA Date column is found by its header (OMSGuru added `Channel Push` before it on
  5 Nov 2026). No such header on a list with rows stops the read instead of showing every SLA as empty.
* The dashboard's NO VMS rows keep the SLA dates returned by Polars (`date` values); the shared
  dashboard publisher serializes them as ISO dates. Orders without a scan must not fail the run
  after the workbook has already been saved and the report sent.
