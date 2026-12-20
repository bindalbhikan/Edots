# AJIO TAT in Rust: shadow runs (Phase 3, started 14 Dec 2026)

The first working in Rust (`rust/crates/ultron-workings/src/ajio_tat/`). **Python stays production**: the 6 PM
`AJIO - TAT daily update` run still reads OMSGuru, raises the real AJIO tickets, sends the form and Telegram, and
saves the master. The Rust part runs **in shadow** right after it, in the same job: it sends nothing to AJIO,
OMSGuru, Telegram, Drive or the sheet, and it never changes the run's exit code. The owner decides when (and
whether) AJIO TAT moves to Rust, once the shadow runs keep matching.

## How a shadow run works

1. The Python run (with `AJIO_TAT_SHADOW=1`, on in the workflow) records what the rules read and what they answered
   (`src/ultron/workings/ajio_tat/shadow.py`): the old master, the OMSGuru lines and history, tracking, the AJIO
   order report, ERP label prints, the clocks it read, the ticket ids and decisions, the new master, the Telegram
   report, the pickup pending message and the summary. It is saved as `output/ajio_tat/shadow/bundle.json`. It holds
   order data, so it stays in the run's output, which is encrypted (`scripts/github/ci_run.sh`).
2. The workflow downloads the newest `rust-*` pre-release binary (`Get the Rust shadow binary` step; no binary = no
   compare, the run goes on).
3. `ultron ajio-tat --shadow output/ajio_tat/shadow` reruns the rules on the same inputs and compares, cell for cell
   and ticket for ticket:

| Check | Compared with Python's |
|---|---|
| orders skipped as complete | ids |
| open pickups read again | ids |
| AWBs tracked | AWBs |
| as of | time |
| ticket decisions | per order: raise / follow-up / already has ticket / courier / over cap |
| master | every cell of every row, and the row order |
| merge counts | new / updated / kept |
| Telegram report | text |
| pickup pending message | text |
| summary counts | TAT and pickup counts |

4. The public log gets one line per check with counts only (`shadow master: same`, `shadow master: 3 cells differ
   (Courier 3)`), then `shadow: N checks, M differ`. The details (order ids, both values) go to
   `output/ajio_tat/shadow/diff.json`, inside the encrypted output: read them with
   `python scripts/github/run_output.py <run id>`. Exit 0 = all same, 1 = some differ.

## The live part (off unless `AJIO_TAT_SHADOW_LIVE=1`)

The time gain Rust is for: the open pickups' OMSGuru searches run side by side (`Client::search_many`, 6 at a time,
`--workers`) instead of one after another, then their order pages. Only reads (GET), each tried again after a
timeout like every GET. It compares the order ids found with Python's and prints both times
(`extra_search_seconds`). It logs in to OMSGuru a second time in the run, which could end another bot's OMSGuru
session, so it is off until the owner turns on the repo variable `AJIO_TAT_SHADOW_LIVE`.

## Same answers on made-up data

`rust/tools/golden.py` runs the whole Python pipeline on made-up orders (`rust/tools/golden_ajio_tat.py`, clock fixed
at 14 Dec 2026 18:05) and saves its bundle as `rust/fixtures/golden/ajio_tat.json`. The test
`rust/crates/ultron-workings/tests/ajio_tat_parity.rs` checks every comparison is the same on it, and that a changed
answer shows as a difference without order ids in the public lines.

## The whole Rust run

`ultron run ajio-tat` (rust/docs/production.md) does the job itself: the reads (the Drive master, OMSGuru, the
couriers' sites through `wire::chrome()`, the ERP, AJIO's order report and tickets), these rules, the pickup tickets
and forms, the master workbook and the Google Sheet, Telegram and the dashboard. It is rehearsed after each Python run
(`ajio-tat = rehearse` in scripts/github/engine.conf) on this bundle. What it sends besides the bundle (the courier
scorecard, the dashboard's numbers, the pickup pending and ticket messages, the form's lines, the workbook) is checked
against the golden run (`rust/fixtures/golden/ajio_tat_outputs.json`, `ajio_tat_book.json`).
