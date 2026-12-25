# Morning brief — `python run.py morning`

**When**: 10 AM IST daily (since 15 Dec 2026; 9:30 AM before: it now starts after the 9 AM `reports` batch has made the Myntra order report) (`morning.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: run the workflow, optionally with a `day`.

**Result** (a brief since 24 Dec 2026, owner; before it was only the sale): one Telegram message, and the same on the
dashboard's and the app's first page (key `brief`, the whole day). A message Telegram does not take makes the run fail. In it: yesterday's sale in units per channel
against the same weekday a week before, with the change in % (a rise of 100% or more as a multiple, `4.2x`, so the 28-wide phone table keeps its
columns), the total and yesterday's cancels.

* **Due today, not ready to ship**: counted as the SLA warning counts it (`sla`), with those already past their time.
* **Failed since last evening** (8 PM): workings whose last run failed; one that worked again is not named. Both are left out for a
  run with a `day`; one that cannot be read is named, never shown as 0.
* OMSGuru: every channel on its own line, the Myntra accounts apart (MAIN = channel MYNTRA, PPMP,
  DBCC = DressBerry CC, FMCC = Fashfun Murcia CC); units by order date, each day read on its own
  (`units_by_channel`, shared with the sale report; a window near the list's ~3,000-line limit is
  read in two halves). Cancelled = item status Cancelled / Cancelled Before Shipping / Removed
  Before Shipping.
* Flipkart FBF from Seller Hub and Myntra SJIT from the partner portal, as in the sale report; the
  morning never asks Myntra itself: it waits up to 35 minutes (`SJIT_WAIT_MINUTES`) for the 30-day order
  report the 9 AM `reports` batch asks for (`ask=False`, since 16 Nov 2026); since 15 Dec 2026 (owner) nothing is
  asked for even when none comes or it holds yesterday only in part: SJIT's missing day is named, never 0.
* Slikk from its brand dashboard, as in the sale report (since 25 Dec 2026: without it the brief's total was below the sale report's). Only the login the sale report saved is used; when it has ended, Slikk is named as not read.
* 2-3 lines on the numbers in English from the agent's free model (Workers AI, `edots.core.llm`);
  left out when the model is not available.
* **Sudden drops** (plan E5): a channel that sold `DROP_MIN_UNITS` (20)+ units on last week's
  same day and sold nothing yesterday (🔴, check the listing / account) or fell `DROP_PCT` (40) %+ (⚠️).
* WhatsApp (when `CALLMEBOT_PHONE` / `CALLMEBOT_APIKEY` are set): the table and drops also go to the owner's own number as text, without the model's lines.
* Returns are not in it: the sale report's RETURN is typed by hand.
