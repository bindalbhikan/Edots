# Claims to raise in time — `python run.py claims-due`

**When**: 12:00 PM IST daily (`claims-due.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`), after the 9 AM batch.
By hand: `/claimsdue`, or `/claimsdue dry` for a trial that sends and saves nothing.

**Why** (owner, 24 Dec 2026): Myntra and Flipkart take a claim only within one week of the order's settlement. The payment reconciliation comes
with the monthly business report, so most of those weeks were over before anyone saw the order.

**Result**: only what can still be claimed: `AGENT WORK/CLAIMS TO RAISE/CLAIMS TO RAISE.xlsx` (the same file every day, sheets MYNTRA and FLIPKART,
the nearest last date first), a Telegram message with that Excel when there is something to claim, and Money > To claim and each portal's Payments on
the dashboard. Nothing is sent to a portal.

## The last date

* **Settled, but short paid or charged too much**: the line's own last payment date + 7 days (`PAYMENT_CLAIM_DAYS_MYNTRA`, `PAYMENT_CLAIM_DAYS_FLIPKART`).
  The last day itself still counts.
* **Never paid**: such an order has no settlement. The portal pays the orders of one delivery day together, so the date counts from the payout that
  paid the account's other orders delivered that day (80 % of them paid; checked on three order months of Myntra MAIN: nearly every order of a
  delivery day is paid on one date, 14 to 16 days later). A day with fewer than 5 deliveries: the delivery day plus what 9 of 10 paid orders of the account took.
  An order with no delivery date in the reports: its order date plus what 99 of 100 paid orders of the account took from the order, so an old
  order is not shown as still claimable; this guess alone never makes an order a claim.
  LAST DATE FROM says which. It is our reading of the rule: the portal may count differently.
* An order whose day's payout is the latest one read is listed a day later: it may still come with it.
* AJIO: no such limit is known, so it is not here; its claims are in the monthly file.

The problems and amounts are the payment reconciliation's own (`payment_recon/recon.py`, `docs/bots/business-report.md`), on the business report's own order
lines, so both say the same of an order. "Not paid, payout missing" is not here: look for the payout first.
Returns the warehouse never received are not here either: `return-recon` lists them, and the orders master shows their last claim date.

## Sources

| Source | For |
|---|---|
| PORTAL REPORTS of the last 4 months (Drive) | orders, returns and settlements of the months already saved |
| Myntra's payment history, per account, from the first month not saved yet to today | the new settlements (nothing is asked for, it is a list) |
| Flipkart's Settled Transactions, the same days up to yesterday | the new settlements: one request a day of Flipkart's 20 (two on the 1st and 2nd) |
| The 9 AM batch's order and return reports | what was delivered or returned since; of Flipkart all 90 days of returns it holds, as a return of a saved month may be cancelled since |

A return counts here whenever it came, not only up to the next month's 14th as in the monthly report: an order returned later would look unpaid.

No day is read from both a saved report and the portal, so no settlement counts twice.

## Never shown wrong

* An account whose settlements, orders or returns cannot be read is named and none of its lines is judged: a returned order would look unpaid.
  Its orders of the last list stay until their last date. The run then ends failed, so the watcher sees it.
* Myntra payouts that come without their order lines are named with their amount: an order in them may look not paid.
* A return or RTO whose money was taken back before its sale is paid is not judged yet: Myntra and Flipkart do this now and then, and the sale's
  payment follows some days later (Flipkart NOV-26: 7 days in the middle). Until then it only looks charged too much.

**On the dashboard**: key `claims_due` (the 300 nearest last dates of each portal) and `run_claims_due`. FIRST LISTED is kept from the last file.

**Settings**: `PAYMENT_CLAIM_DAYS_MYNTRA`, `PAYMENT_CLAIM_DAYS_FLIPKART` (7), `CLAIMS_DUE_WAIT_MINUTES` (3: how long to wait for Myntra's morning reports).
