# Morning reports batch — `python run.py reports`

**When**: 9 AM IST daily (`reports.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), since
15 Dec 2026. A second try at 12:30 PM, only when no run of the day succeeded (`ifFailedToday`): Myntra jobs already
made are reused and a Flipkart or AJIO file already saved is not asked for again. By hand: `/reports` (optionally a
report day, YYYY-MM-DD).

**Why** (owner, 12 and 14 Dec 2026, phase 1 of `ULTRON REWRITE TECH DECISION 2026-12-12.md`): the one time of day
the bots ask the portals for reports. The data is the same all morning, so asking again only spends time: every
working reads what this run made and none asks a portal for a fresh report. The workings that read them start at
10 AM or later.

**What it asks for** (three parts, side by side; one failing does not stop the others):

| Part | Reports | Kept where | Read by |
|---|---|---|---|
| Myntra (`myntra_reports.pipeline`, `docs/bots/myntra-reports.md`) | each account's 30-day orders, returns and return deliveries, listings and inventory snapshots, the SPF master's other windows (orders 31-60 days, SJIT returns) and at most one older order month the SPF master still lacks (`MYNTRA_SPF_OLD_ORDERS_NEW`, 1) | jobs on the partner portal (owner, 16 Nov 2026: no file); the return delivery workbook | SPF master 10 AM, morning 10 AM, Myntra Ads 11 AM, grouping 12 PM, sale 3:30 PM, portal sale 5:30 PM, courier scorecard 6:30 PM, Myntra TAT, MasterSheet 1 AM (the day before's listings) |
| Flipkart | Orders of the portal sale's 60 days (to yesterday), one request a day | Drive `AGENT WORK/FLIPKART/DAILY REPORTS/FLIPKART ORDER REPORT <first> TO <last>.xlsx` (`core/daily_reports.py`) | portal sale 5:30 PM |
| Flipkart | Returns of the last 135 days (to yesterday), three requests of 45 days each a day: the older ones show which returns of the weeks before are still open | Drive `AGENT WORK/FLIPKART/DAILY REPORTS` (`core/daily_reports.py`, kind `returns`) | return reconciliation 9 PM |
| AJIO | returns (RTV, 30 days a file) and credit notes (7 days a file) of the AJIO SPF master's windows to today; orders of the portal sale's 60 days | Drive `AGENT WORK/AJIO/DAILY REPORTS/AJIO <KIND> REPORT <first> TO <last>.xlsx` | AJIO SPF 10 AM, portal sale 5:30 PM |

A new set of a kind moves the older files of that kind to the Drive trash (`daily_reports.save_set`).

* **Flipkart's quota**: about 20 report requests a day; this run uses three (Orders and two for Returns; one failing does not stop the others; the monthly runs on the 2nd / 15th and the
  return analysis on the 10th / 15th use a few more). Wait: `FLIPKART_REPORT_WAIT_MINUTES` (45).
* **Left live on purpose**: the AJIO TAT order report (6 PM): its pickup times change during the day, and a 9 AM file
  would raise wrong "pickup not done" tickets. The lists and APIs that answer at once and hold the state of now
  (OMSGuru, the ERP, Myntra Ads, AJIO / Myntra tickets, the MasterSheet's listings pages). Same-day numbers (`sale
  today`, the evening summary, chat questions on today). The monthly reports stay with `portal-reports` (2nd, 15th)
  and `returns` (10th, 15th). A back-fill run by hand (portal sale `--from`, sale `--from`) asks for the days no
  saved report holds.
* **A late or failed report**: the run ends with exit 1 and Telegram names what was not saved (the Myntra part sends
  its own message). The workings never ask instead: they name what is missing and leave it out, never 0. AJIO SPF
  waits up to `REPORTS_WAIT_MINUTES` (30) for the batch's files, then posts nothing that day (a dry run, the missing
  days named); the portal sale reads the newest Flipkart file for the days it holds and leaves AJIO or Myntra out
  when their reports are missing; the Myntra workings wait for the batch's job and name the days it does not hold.
* The parts' code is loaded before they start side by side (`load_parts`): on 15 Dec 2026 two parts imported openpyxl
  at the same moment, it broke, and the Flipkart and AJIO files were missing that day.
* `--only myntra|flipkart|ajio`: one part; `--date YYYY-MM-DD`: another report day (yesterday by default).

**A window that has only just begun** (24 Dec 2026): AJIO answers "No records found" for it and no file comes. The newest file then
holds every record up to the last day and its name says so (`up_to`, at most 7 days); a longer gap or one in the middle stays named as
missing. Before that the AJIO SPF run waited 30 minutes, called the report missing and paused its tickets in the first days of every window.
