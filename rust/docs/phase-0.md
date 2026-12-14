# Phase 0: where the bots' time goes (14 Dec 2026)

Measured before any Rust work, so we know what a rewrite can and cannot speed up.

## Sources

- GitHub's job and step times for every bot run since 7 Dec 2026: 855 runs, 1,082 jobs.
- The bots' own timing log lines (hyperlogs) for AJIO TAT, Flipkart listing file and Zero TD on 14 Dec.
- CPU and peak memory were not in the public logs (the bot's log is encrypted). From now on every run's
  public log ends with one line from `scripts/github/measure_run.py` (see below).

## Setup is not the problem

| | Median | p90 | Max |
|---|---|---|---|
| Job setup (start, checkout, Python and packages) | 8 s | 14 s | 59 s |
| Package install alone (uv, cached) | 5 s | | |

Setup is 161 of 3,197 job minutes (5 %). A prebuilt Rust binary would save a few seconds a run, no more.

## The long runs

| Bot | Median | Max |
|---|---|---|
| ajio-spf | 65 min | 74 min |
| myntra-spf | 56 min | 121 min |
| myntra-calc | 38 min | 43 min |
| myntra-reports | 20 min | 46 min |
| master-sheet | 14 min | 15 min |
| ajio-tat | 11 min | 20 min |
| flipkart-listing-file | 10 min | 14 min |
| business-report | 9 min | |
| erp-oms-return | 8 min | 10 min |
| returns | 6 min | |
| morning | 5.5 min | |

## What a run waits on

- **AJIO TAT, 615 s:** about 600 s is waiting on portals. seller.ajio.com 378 s (148 calls); OMSGuru 210 s
  (697 calls, of them 336 order searches one after another, 82 s); about 260 s of gaps between calls.
  Our own work (tables, sheet) is about 10 to 15 s.
- **Flipkart listing file, 567 s:** 561 s is Flipkart's listing pages read one after another
  (`listingsDataForStates` 464 s over 408 calls); about 6 s of our own work. The archived listings were read
  twice (about 189 s) because 4 of 15,716 rows were missing after the first read.
- **Zero TD, 5.7 min:** mostly waiting for the phone's job to finish.

## What this means for Rust

The bots are portal-bound, not CPU-bound. Rust by itself will not make AJIO SPF or AJIO TAT much faster.
The real gains come from how the new clients call the portals:

1. Run independent calls side by side (OMSGuru order searches, Flipkart listing pages), within each portal's limits.
2. Ask once: no second full read because a few rows are missing; read only those.
3. Lower memory and a single binary help the big sheets (MasterSheet, SPF) and the phone / PC runs.

## Reading the new numbers

From the next run on, the public log of each run ends with:

```
measure: wall 615.2 s · cpu 14.8 s (user 12.1, sys 2.7) · waiting 600.4 s (98%) · peak memory 412 MB
```

To list them for all runs since a day (needs the GitHub CLI, `gh`):

```
python scripts/github/run_measures.py --since 2026-12-15 --logs
```

It prints a Markdown table per bot: setup and run time (median), CPU, waiting share and peak memory.
