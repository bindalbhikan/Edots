# Evening summary — `python run.py evening`

**When**: 8 PM IST daily (`evening.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: run the workflow.

**Result**: one Telegram message, nothing written.

* Today's sale so far per channel (OMSGuru order lines, units by order time) against the same
  weekday last week up to the same time of day (the change as in the morning report: % or, from +100%, `4.2x`),
  with today's cancels.
* Orders due today and still not ready to ship (the SLA warning's rule), with how many passed their SLA.
* Every bot that ran today (GitHub Actions runs of the day in IST): runs and failures, with links
  to failed runs. Cancelled runs are not failures.
* 2-3 lines from the agent's free model on the day and what to watch tomorrow.

**On the dashboard**: The day so far on the dashboard's Today page (key `day`) is refreshed by this run. The orders due are counted as the SLA warning counts them: Myntra from its Seller API. A run with `--no-telegram` sends nothing.
