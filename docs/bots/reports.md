# Morning reports batch — `python run.py reports`

**When**: 9:40 AM IST daily (`reports.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), since
15 Dec 2026. A second try at 12:30 PM, only when no run of the day succeeded (`ifFailedToday`): Myntra jobs already
made are reused and a Flipkart file already saved is not asked for again. By hand: `/reports` (optionally a report
day, YYYY-MM-DD).

**Why** (owner, 12 Dec 2026, phase 1 of `ULTRON REWRITE TECH DECISION 2026-12-12.md`): the one time of day the bots
ask the portals for the reports that a portal takes minutes to make, so no working waits for a portal. The workings
that need them start at 10:45 AM or later and only read what this run made.

**What it asks for** (two parts, side by side; one failing does not stop the other):

| Part | Reports | Kept where | Read by |
|---|---|---|---|
| Myntra (`myntra_reports.pipeline`, `docs/bots/myntra-reports.md`) | each account's 30-day orders, returns and return deliveries, listings and inventory snapshots, the SPF master's other windows | jobs on the partner portal (owner, 16 Nov 2026: no file); the return delivery workbook | SPF master 10:45 AM, morning 10:45 AM, Myntra Ads 11 AM, grouping 12 PM, sale 3:30 PM, portal sale 5:30 PM, courier scorecard 6:30 PM |
| Flipkart | Orders of the portal sale's 60 days (to yesterday), one request a day | Drive `AGENT WORK/FLIPKART/DAILY REPORTS/FLIPKART ORDER REPORT <first> TO <last>.xlsx` (`core/daily_reports.py`; one file, an older one trashed) | portal sale 5:30 PM |

* **Flipkart's quota**: about 20 report requests a day; this run uses one (the monthly runs on the 2nd / 15th and the
  return analysis on the 10th / 15th use a few more). Wait: `FLIPKART_REPORT_WAIT_MINUTES` (45).
* **Not here**: AJIO's order / RTV / credit note reports download at once (no queue), so AJIO SPF (9 AM), AJIO TAT
  (6 PM) and the portal sale fetch them as they run; OMSGuru, the ERP and Myntra Ads answer at once too. The monthly
  reports stay with `portal-reports` (2nd, 15th) and `returns` (10th, 15th). The MasterSheet (1 AM) still asks for
  its own Myntra listings snapshot (it runs before this batch).
* **A late or failed report**: the run ends with exit 1 and Telegram names what was not saved (the Myntra part sends
  its own message). The workings run without it and name it, never 0: the portal sale reads the newest Flipkart file
  saved for the days it holds; the Myntra workings keep their rule of 16 Nov 2026 (a job missing or holding the days
  only in part gets one new report, named).
* Same-day numbers (`sale today`, the evening summary, chat questions on today) use the portals' live lists, not these
  reports.
* `--only myntra|flipkart`: one part; `--date YYYY-MM-DD`: another report day (yesterday by default).
