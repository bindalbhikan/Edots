# Rust in production: `ultron run`, rehearsals and the engine switch

The owner's call of 20 Dec 2026: Ultron moves to Rust, working by working, with the Python code kept as the way back
(the last Python-only production state is commit ae8c605, and its source zip is on the owner's project folder).

A shadow (shadows.md) only reruns a working's rules on what the Python run read. A **whole Rust run**
(`ultron run <bot>`) does the job itself: it logs in, reads the portal, applies the rules and sends the report.
A bot moves to Rust in three steps:

1. **Whole run written**: `ultron run <bot>` exists (`crates/ultron-cli/src/run.rs`), each part checked against
   Python on goldens (rules: the shadow goldens; page reading: `fixtures/golden/*.json`).
2. **Rehearsal** (`rehearse` in `scripts/github/engine.conf`): every scheduled run, Python runs the bot as before, then the Rust
   run does the same job with every outward step held back (no push, no Telegram, no upload). It compares what it
   would have sent with what the Python run recorded (`output/shadow/<bot>/bundle.json`); the public log shows
   `rehearsal <bot> <check>: same | differs` (for a check whose values name SKUs or stock, only how many items
   each side has), the values stay in the encrypted output (`rust-run/<bot>/rehearsal.json`). A check may reach into a
   recorded value (`result.text`: the bundle's `result` -> `text`).
   A check named like `/calc/text` is one part of a recorded value (a JSON pointer), compared by value (Python's 0 and
   0.0 alike).
3. **Production** (`rust`): the Rust run is the bot. Python runs only when Rust stops before sending anything
   (exit 3) or has no Rust run for those arguments (exit 2), so a Rust fault never costs a run. A failure after
   something was sent is told on Telegram as Python tells it (the cause from `failures.rs`, marked "Rust"), and the
   run's log goes to Drive AGENT LOGS (`ultron hyperlog`, masked like core/hyperlog.py).

## The switch

`scripts/github/engine.conf` holds one line per bot (`stock = rust`); a bot not listed runs on Python. The repo variable
`RUST_ENGINE` overrides a line without a commit (`stock=python,inv-push=rust`): that is the way back for one bot.
Rust's own network calls are on only inside `ultron run` steps (`ULTRON_RUST_LIVE=1`, set by `ci_run.sh`); a
rehearsal still logs in and reads (an extra OMSGuru export for the stock alert) but sends nothing.

## Bots

| Bot | Whole Rust run | Engine | Notes |
|---|---|---|---|
| `inv-push` (OMSGuru inventory push) | ✅ login, channels, Push Inventory, summary | rust (20 Dec: rehearsal picked the same channels) | `--dry-run` too; `--retry-failed` (inv-retry) stays Python |
| `stock` (Stock-out alert) | ✅ login, inventory exports per warehouse, order list lines (`omsguru::lines`, golden `order_lines.json`), rules, report inline or with the Excel | rust (20 Dec: rehearsal sent the same text) | |
| `sla` (SLA warning, 12 PM and 3 PM) | ✅ login, order list lines, each Myntra account's WP lines from the Seller API (token read from OMSGuru's channel page; a failed account keeps OMSGuru's lines), channel names from agent.toml, report inline or with the Excel | rust (20 Dec: rehearsal after the 429 fix the same) | a rehearsal uses the Python run's clock (same over / today); 20 Dec: order list the same, MAIN's Seller API read hit HTTP 429 in Rust (Python's 15 Dec 429 wait was not ported: now it is) |
| `listings` (Listing health, 11:30 AM) | ✅ login, inventory exports, listing export (from the first warehouse), checks, Failed tab, UnManaged count, report | rust (20 Dec: second rehearsal same counts and text; the first differed by a few minutes of live stock) | |
| `labels` (Label check, 6 PM) | ✅ ERP login and report 62 from LABEL_ERP_DAYS back, order list lines, checks, packer table, report | rust (20 Dec: the 6 PM rehearsal the same) | |
| `weekly` (Weekly review, Mondays) | ✅ order list lines, ERP packers, review, the model's take (`ultron_core::llm`: the same model choice, keys, fallbacks and key rests as core/llm.py) | rust (20 Dec: rehearsal review the same) | a rehearsal asks no model and compares the review without it |
| `mis` (Monthly MIS, the 2nd) | ✅ order list lines, MIS_RATES in written order, rows, the model's plan | rust (20 Dec: rehearsal MIS text the same) | `--day` too |
| `deadstock` (Dead stock, the 1st) | ✅ inventory exports, 90 days of order lines, dead and slow, the model's take | rust (20 Dec: second rehearsal the same; the first differed in one slow count, live stock moving between the two runs) | |
| `evening` (Evening summary, 8 PM) | ✅ order list lines (SLA_ORDER_DAYS and last week's same weekday), sale table, cancels, lines due or overdue, each watched bot's runs today from GitHub's run lists (`services::GitHub`, GITHUB_TOKEN; a workflow not read is left out as in Python), the model's take | rehearse | a rehearsal uses the Python run's clock and, for channels with equal units, its table order; it asks no model and compares the text with the Python run's lines put in |
| `ready-stock-orders` (Ready stock orders, 10:01 AM) | ✅ READY STOCK MASTER SHEET and ORDER SHEET from Drive, order list lines from READY_STOCK_DAYS back in one window per warehouse (`order_lines_range`), the shadow's rules (ready lines, merge, removed styles), ORDER SHEET written anew and put back on Drive (`Ctx::put_drive`), the text and the NEW ORDERS sheet | rehearse | a rehearsal runs after Python has put its sheet on Drive: it merges into the sheet as Python read it (bundle `in`) and checks its own read of the Drive file against the sheet Python wrote (`sheet read back`); `--since` and `--no-upload` too; the dashboard push of `run_ready-stock-orders` as run_bot does |
| `stock-update` (Stock update, 10 AM) | ✅ MASTER-SKU.xlsx and the day folders from Drive, the last STOCK ADD.xlsx and a later STOCK REMOVED.xlsx of it, the shadow's rules (list check, what to remove, what is still in the rack, what to add) plus the second run of a day (`change_plan`), OMSGuru on its own session (`omsguru::stock`: rack list, the REMOVE and ADD imports, the putaway completed), STOCK REMOVED / STOCK ADD / STOCK CHANGED.xlsx put in today's folder, the text; the dashboard push of `run_stock-update` as run_bot does | rehearse | a rehearsal runs after Python has changed the rack: it reads Drive itself (`wanted`, `last`, `added`), reads the rack once (`result.rack_after`), and replays the Python run's rack readings, the import's refusals and the putaway in Python's order (`start`, `remove_plan`, `add`, `result.removed` / `put_in` / `failed` / `notes` / `missing` / `text`); a second run that moved a changed list is not replayed (the Python run rewrote today's STOCK ADD.xlsx: only `change.goal`), one that found the list the same is (`already`); `--dry-run` too (`dry`); `--no-telegram` stays Python (it still changes OMSGuru and Drive there) |
| `erp-oms-return` (ERP to OMSGuru returns, 8 PM) | ✅ ERP login, GRN (report 58) and dispatch (report 62) typed as Python types them, the last ERP TO OMSGURU RETURN.xlsx read as pandas read it, the shadow's rules (GRN lines, what the sheet knew, AWBs to try, answers on the lines, SUMMARY figures, text), each AWB tried on ERP_OMS_WORKERS OMSGuru sessions side by side (`omsguru::accept`, a port of accept.py: search, order pages, the Quick Returns form filled and posted, the note, read back; stopped after 40 failures in a row), the workbook written with the same cells, formats and SUMMARY formulas (`erp_oms_return::write_book`) and put on Drive, the text | rehearse | a rehearsal runs after Python has accepted and uploaded: it reads the GRN itself (`lines.*`), merges into the sheet as Python read it (bundle `prev`; `sheet read back` checks its own read of the Drive file against the sheet Python wrote), puts Python's answers on the lines (bundle `results`) and compares `jobs`, `out.*`, `summary.*`, `stopped`, `test` and `text`; it reads back the order pages of up to ERP_OMS_REHEARSAL_READS (20) tried AWBs (GET only) against what Python read (`order pages read back`); `--dry-run`, `--no-upload` and `--limit` too; `--no-telegram` stays Python (it still accepts and uploads there) |
| `ajio-ads` (AJIO ads / TOT gap, the 3rd and the 5th) | ✅ SRM login and statement of accounts from STATEMENT_FROM to yesterday, the shadow's rules (G4 per month, the TOT charge per service month, GST, ratio as Python's Decimal), the workbook written with engine.py's look and read back as openpyxl reads it, put on Drive AJIO/Ajio Ads Gap Working/output (`Ctx::put_drive`), the Telegram table and workbook, the dashboard's month lines (`Ctx::publish`) | rehearse | a rehearsal takes the Python run's window and, with `--if-missing`, builds when the Python run built; it compares the statement read, the window, the saved sheet, the text and the dashboard lines; `--if-missing` and `--no-upload` too |
| `flipkart-calc` (Flipkart calculator) | ✅ Seller Hub login, tier and active listings (each listing's first package in the answer's order), a sample listing per brand / category / package / profile, its quotes at every whole rupee from 100 to 3,000 (4 at a time, as Python), the rate cards, the Final TP file (newest .xlsx in FLIPKART/PRICE UPDATE, or `--file`), Flipkart's reverse prices, the shadow's rules (slabs, checks, profiles, TP TO SP, SP TO TP, message), the workbook (`ultron_sales::flipkart_calc_book`: the same cells, formulas, cached results, names, tables, list checks and formats as xlsxwriter's, checked cell by cell against the golden run's workbook) put on Drive FLIPKART/CALCULATOR, the Telegram message with its link | rehearse | a rehearsal reads Seller Hub again and compares each part of the Python run's `calc` (`/calc/<part>`, numbers by value): listings, samples, quotes, targets, reverse prices, slabs, checks, profiles, both tables, the profiles left out and the message (with the Python run's day and link); `--file` and `--no-upload` too |
| every other bot | not yet | python | the shadow keeps comparing the rules |

Not possible in Rust yet: the Myntra partner portal, Myntra pricing and the courier sites need a Chrome-like TLS
client (wire.md), so the workings that use them stay on Python whatever the switch says.
