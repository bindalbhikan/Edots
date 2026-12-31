# Workflows

Every workflow's name starts with its group, so the Actions tab lists them grouped: `Group - What it does`.
The file names stay the same (the Telegram worker, the app and the work schedule start workflows by file name).

When they run: the bots have no GitHub schedule. The Cloudflare worker starts them at their times
(`SCHEDULE` in `worker/src/worker.js`, listed in the work schedule sheet); GitHub's own schedule skipped runs.
A workflow started by another one is noted below.

Only `main` is kept. The two agent workflows that change code push a branch of their own and open a pull request
(model-written code never reaches main with a write token, bug report #8); `Dev - Delete AI branches` deletes
that branch as soon as the pull request is merged or closed.

When you rename a workflow (its `name:` line), also change it in the `workflow_run` lists of
`agent-watch.yml`, `ci-fix.yml` and `business-report.yml`: they follow workflows by name.

## Reports
sale, morning, evening, weekly, monthly and business reports.

| Workflow | File |
|---|---|
| Business reporting | `business-report.yml` |
| Bank match | `bank-match.yml` |
| Claims to raise in time | `claims-due.yml` |
| Orders master (every order of the year, a file for each portal) | `orders-master.yml` |
| Dead stock | `deadstock.yml` |
| Reorder list | `reorder.yml` |
| GST, TCS and TDS | `gst.yml` |
| Return reconciliation | `return-recon.yml` |
| Evening summary | `evening.yml` |
| Monthly MIS | `mis.yml` |
| Morning | `morning.yml` |
| Morning reports batch (9 AM: every report the workings read) | `reports.yml` |
| Penalties and notices | `notices.yml` |
| Portal reports (monthly) | `portal-reports.yml` |
| Portal sale | `portal-sale.yml` |
| Return analysis | `returns.yml` |
| Daily sale | `sale.yml` |
| Weekly review | `weekly.yml` |

## Myntra
Myntra portal bots.

| Workflow | File |
|---|---|
| Ads report | `myntra-ads.yml` |
| Calculator | `myntra-calc.yml` |
| Monthly expense | `myntra-expense.yml` |
| Colour grouping | `myntra-grouping.yml` |
| Listing sheets | `myntra-listing.yml` |
| Order + return history | `myntra-history.yml` |
| Courier OTP | `myntra-otp.yml` |
| Monthly payment | `myntra-payment.yml` |
| Daily reports (by hand; daily inside `reports.yml`) | `myntra-reports.yml` |
| SPF master | `myntra-spf.yml` |
| Courier scorecard | `myntra-tat.yml` |
| Zero TD | `myntra-zero-td.yml` |
| VMS report | `vms.yml` |

## AJIO
AJIO portal bots.

| Workflow | File |
|---|---|
| Ads TOT gap | `ajio-ads.yml` |
| SPF run | `ajio-spf.yml` |
| TAT daily update | `ajio-tat.yml` |
| SLA reminder | `ajio-reminder.yml` |

## Flipkart
Flipkart portal bots.

| Workflow | File |
|---|---|
| Calculator | `flipkart-calc.yml` |
| Listing file | `flipkart-listing-file.yml` |
| Final TP update | `flipkart-price.yml` |
| TAT daily update | `flipkart-tat.yml` |

## OMSGuru
OMSGuru inventory, listings, the SKU master and returns from the ERP.

| Workflow | File |
|---|---|
| Returns from ERP | `erp-oms-return.yml` |
| Inventory push | `inv-push.yml` |
| Failed listing retry | `inv-retry.yml` |
| MasterSheet rebuild | `master-sheet.yml` |

## Ops
daily checks and stock work across all channels.

| Workflow | File |
|---|---|
| Label check | `labels.yml` |
| Listing health | `listings.yml` |
| Ready stock orders | `ready-stock-orders.yml` |
| Order reconciliation | `order-recon.yml` |
| SLA warning | `sla.yml` |
| Returns SMS catch-up | `sms-catchup.yml` |
| Stock update | `stock-update.yml` |
| SKU mapping | `sku-map.yml` |
| Stock-out alert | `stock.yml` |
| Ticket follow-up | `ticket-followup.yml` |

## Agent
the AI agent: Telegram chat, checking every bot run, code changes and fixes (these two open a pull request).

| Workflow | File |
|---|---|
| Chat | `agent-chat.yml` |
| Watch runs + work schedule | `agent-watch.yml` |
| AI fix on failure (opens a PR) | `ci-fix.yml` |
| Code change (opens a PR) | `code-change.yml` |
| eDots scrape public pages (Scrapling, by recipe, by hand; scripts/scrape/README.md) | `edots-scrape.yml` |

## Dev
code checks, docs, the app build, Cloudflare deploy and branch cleanup (not bots).

| Workflow | File |
|---|---|
| Delete AI branches | `branch-cleanup.yml` |
| Cloudflare deploy | `cloudflare-deploy.yml` |
| Docs sync | `docs-sync.yml` |
| Phone app | `phone-app.yml` |
| Lint | `lint.yml` |
| Tests | `tests.yml` |

Started by another workflow:
- `agent-watch.yml` after every bot run (and on a push that changes the schedule or a workflow).
- `business-report.yml` after `portal-reports.yml` and `returns.yml`.
- `ci-fix.yml` after a failed AJIO SPF, Myntra SPF or business report run.
- `docs-sync.yml`, `tests.yml`, `lint.yml`, `phone-app.yml` on a push.
