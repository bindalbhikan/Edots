# Shadows: Flipkart, sale and business report workings

`crates/ultron-sales` holds the Rust ports of the Flipkart, sale and business report workings. Each runs in
**shadow** next to its Python bot: Python stays production; nothing here sends, writes to a portal or Drive, or
changes a run's exit code. The owner decides when a bot moves to Rust, once its shadow runs match.

## How a shadow run works

1. The bot's workflow sets `RUST_SHADOW=1` (off when the repo variable `RUST_SHADOW` is 0) and downloads the newest
   prebuilt `ultron` (`.github/actions/rust-shadow`, the `rust-*` pre-release of `Dev - Rust release`).
2. The Python run records what its rules read and what they answered with
   `src/ultron/workings/core/rust_shadow.py` (`start(bot)`, `put`, `now`, `settings`, `save`) into
   `output/shadow/<bot>/bundle.json`. A table is `{"columns", "dtypes", "rows"}`, a time
   `"YYYY-MM-DD HH:MM:SS.ffffff"`; a dict whose order matters is recorded as `[[key, value], ...]`. Recording never
   stops a run: a failure logs a warning and turns recording off.
3. After the run, `scripts/github/ci_run.sh` runs `ultron shadow <bot> --dir output/shadow/<bot>` for every bundle
   (Myntra bundles go to `ultron myntra`, AJIO TAT has its own step). The public log shows only check names and
   counts; every difference, with the values, is in `output/shadow/<bot>/diff.json` inside the encrypted output.
   Exit 0 = same as Python, 1 = differences, 2 = no shadow in this build.

## Workings

| Bot | What the Rust shadow reruns | Checks | Tested against |
|---|---|---|---|
| `morning` | the channel table (order, the 4-character change cells), the cancels line, the sudden-drop alerts, the whole Telegram text (the model's lines taken as Python wrote them) | table and alerts, Telegram report | 3 whole Python runs (busy day with every kind of line and alert, a quiet day, FBF and SJIT failing) |
| `flipkart-tat` | the AJIO TAT rules on Flipkart's orders: skip list, AWBs to track, report build, Flipkart SLA deadline per invoice, merge, tracking, status, Telegram summary | skipped orders, AWBs tracked, as of, master cell by cell and row order, merge counts, summary counts, Telegram report | a whole Python run on made-up orders (complete, open, pending replaced by invoice, kept, missing and broken SLA dates, Ekart scans, a tracking failure) |

The golden runs are `rust/tools/golden_sales.py` (called by `rust/tools/golden.py`): the production `run()` of each
bot with every outside service stubbed and the clock fixed; the bundles are `rust/fixtures/golden/morning.json` and
`flipkart_tat.json`, the tests `crates/ultron-sales/tests/parity.rs`.

## Found on the way

- Morning: a channel that fell to 0 shows `0.0x` in the change column (Python's `change_cell` turns "-100%", 5
  characters, into a multiple). Rust gives the same on purpose; the 🔴 alert under the table still names it.
