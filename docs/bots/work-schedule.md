# Agent work schedule — `python run.py work-schedule`

**When**: after every bot run (the `schedule` job of `agent-watch.yml`, `workflow_run` on the bot
workflows; not after the inventory push, whose runs the next update counts), and on every push to
main that changes the tasks (the work schedule's `TASKS` / `WORK`, the worker's `SCHEDULE`, `run.py`
or a workflow), so a new tool or a new run time is on the sheet at once. By hand: run Agent watch
with an empty `run_id` (`month` = YYYY-MM rebuilds that month).

* Drive `BINDAL EXPORTS/AGENT WORK/AGENT REPORT WORK SCHEDULE REPORT.xlsx`:
  * **SCHEDULE**: every scheduled task, sorted PORTAL A to Z then TASK NAME A to Z with filter buttons
    on the header (both sorts shown on them; owner's rule, 1 Nov 2026), SR / PORTAL (AJIO, ALL CHANNELS,
    FLIPKART, MYNTRA, OMSGURU: `PORTAL_OF_WORKFLOW` / `PORTAL_OF_TASK`) / TASK NAME / TIME / DAILY/WEEKLY / WORK (what it
    does, `WORK` in the pipeline; the month sheets have WORK as their last column). The list is `TASKS`
    in `work_schedule/pipeline.py`, the same as `SCHEDULE` in `worker/src/worker.js`: a new
    scheduled task goes in both.
  * **One sheet a month** (`OCT-26`): the same columns, then a column per day (header row 1,
    weekdays row 2 (the fixed columns and WORK span both rows; the filter buttons and the same sort
    on row 2), tasks from row 3, no title rows; SCHEDULE left-aligned: the layout set by hand
    on 28 Oct 2026, kept by every update). A box on each day
    the task is due: ☑ (green) once its workflow ran successfully, ☐ while not, red once the day's
    slot is 12 h (`SLOT_HOURS`) past, grey = not due that day.
* Filled from the GitHub Actions run history, not by the bots: one writer (runs queue in the
  `work-schedule` concurrency group), and every update rebuilds this month (and last month, early
  on the 1st) from all successful runs, so a missed update fixes itself.
* A run counts for the latest slot of its workflow at or before its start, within 12 h (a re-run
  by hand after a failure ticks the box too). Inventory push: ☑ when all 8 runs (6 AM - 3 AM) passed.
* No box before a workflow's first successful run (the repo's history starts 24 Oct 2026, 10:25 PM IST).
* Only this month's sheet (and SCHEDULE) is rewritten; older month sheets stay as they are. Edits
  made by hand in the current month's sheet are overwritten.

## Runtime schedule changes (25 Nov 2026)

The app and Telegram can pause/resume or move future starts through shared controls.
The report reads the operations service's baseline and revision history, and counts a slot only while its
revision was active. Earlier days remain unchanged. A task with changed times is labelled
Changed (app schedule) rather than showing one historical time as if it applied all month.
The schedule job receives DASHBOARD_URL and DASHBOARD_TOKEN to read this source.
An unavailable or incomplete shared source fails the rebuild instead of publishing guessed due figures.
Default TASKS and WORK remain the documented baseline.

## Hyper logs (`core/hyperlog.py`)

Every bot run (`run_bot`) writes a detailed log: header (bot, arguments, GitHub run, commit,
host), everything the bot's loggers say down to DEBUG with time to the millisecond, thread,
module, function and line, every HTTP call (method, host/path without the query, status, seconds,
size) and a footer (OK / FAIL, exit code, minutes, the full traceback). Passwords, tokens,
cookies, Bearer keys, Telegram bot tokens and long keys are masked first. On GitHub (or locally
with `HYPERLOG_UPLOAD=1`) it goes to Drive `AGENT WORK/AGENT LOGS/<OCT-26>/<29-10-26>/<BOT>
<05.31 PM> <OK|FAIL> #<run id>.log` through the owner's OAuth token (every bot workflow has the
Drive secrets for it). `HYPERLOG=0` turns it off. The logs are only on Drive, not in the
reporting sheet (a LOGS tab there was removed on request, 29 Oct 2026). An upload problem never fails the run.


## Times moved in the code (14 Dec 2026)

When a task's time is changed in `TASKS` (and the worker's `SCHEDULE`), its entry gets
`before=((first day of the new time, old slots),)`, so the days before the change are still checked against the
time the task really ran at. Without it the month sheet re-checked every earlier day against the new time and
marked runs that happened as not done (the 13 Dec move of stock-out to 10:30, ready stock to 10:01 and the
failed listing retry to 10:15 turned Dec 1-13 red for those rows; the return analysis moved from 2 PM to
9:50 AM the same way; its 15th run moved on to 1 PM from 16 Dec 2026). Add a `before` entry with every code time change.

## Rust shadow (14 Dec 2026)

`rust/docs/shadows.md`: each run records the tasks with their schedule history, the successful GitHub runs it read
and the sheets as written (every day's mark and colour, the SCHEDULE rows, today's counts) in
`output/shadow/work-schedule/bundle.json` (`RUST_SHADOW`, on). The prebuilt Rust `edots-ops shadow work-schedule`
rebuilds the marks from the same history and compares (5 checks). It sends nothing, writes no workbook and never
fails the run; the public log shows counts only.
