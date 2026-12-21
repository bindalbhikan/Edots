# Morning report — `python run.py morning`

**When**: 10 AM IST daily (since 15 Dec 2026; 9:30 AM before: it now starts after the 9 AM `reports` batch has made the Myntra order report) (`morning.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: run the workflow, optionally with a `day`.

**Result**: one Telegram message, nothing written anywhere: yesterday's sale in units per channel
against the same weekday a week before, with the change in % (a rise of 100% or more as a multiple, `4.2x`, so the 28-wide phone table keeps its
columns), the total and yesterday's cancels.

* OMSGuru: every channel on its own line, the Myntra accounts apart (MAIN = channel MYNTRA, PPMP,
  DBCC = DressBerry CC, FMCC = Fashfun Murcia CC); units by order date, each day read on its own
  (`units_by_channel`, shared with the sale report; a window near the list's ~3,000-line limit is
  read in two halves). Cancelled = item status Cancelled / Cancelled Before Shipping / Removed
  Before Shipping.
* Flipkart FBF from Seller Hub and Myntra SJIT from the partner portal, as in the sale report; the
  morning never asks Myntra itself: it waits up to 35 minutes (`SJIT_WAIT_MINUTES`) for the 30-day order
  report the 9 AM `reports` batch asks for (`ask=False`, since 16 Nov 2026); since 15 Dec 2026 (owner) nothing is
  asked for even when none comes or it holds yesterday only in part: SJIT's missing day is named, never 0.
* 2-3 lines on the numbers in English from the agent's free model (Workers AI, `edots.core.llm`);
  left out when the model is not available.
* **Sudden drops** (plan E5): a channel that sold `DROP_MIN_UNITS` (20)+ units on last week's
  same day and sold nothing yesterday (🔴, check the listing / account) or fell `DROP_PCT` (40) %+ (⚠️).
* WhatsApp (when `CALLMEBOT_PHONE` / `CALLMEBOT_APIKEY` are set): the table and drops also go to the owner's own number as text, without the model's lines.
* Returns are not in it: the sale report's RETURN is typed by hand.

**Rust shadow** (14 Dec 2026, `rust/docs/shadows.md`): the run records the channel counts, the notes and the texts
(`output/shadow/morning/bundle.json`, `RUST_SHADOW`, on); the prebuilt Rust `edots-ops shadow morning` reruns the rules on them
and compares. It sends nothing and never fails the run; the public log shows counts only.
