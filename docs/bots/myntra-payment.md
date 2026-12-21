# Myntra monthly payment (`myntra-payment`)

**When**: 9 AM IST on the 3rd of every month (`myntra-payment.yml`, started by the worker's cron, `SCHEDULE` in
`worker/src/worker.js`). On demand: `/myntrapay` or Telegram 📋 Menu > 🛍 Myntra > 💰 Monthly payment.

What Myntra paid each seller account in the month before (owner, 10 Dec 2026), to Telegram only; nothing is written.

* Source: partner portal Payments > Payment Summary, `GET /api/partners/report/summary/payment-history`
  (`type=TOTAL`, paged), on each account's saved portal login (`portals/myntra.py` `ACCOUNTS`: MAIN, DBCC, FMCC, EXIM).
* A payout counts in the month of its `paymentDate`, once per UTR (the range asked is one day wider each side).
* Per account: total, prepaid, postpaid, number of payouts; then the total of the accounts read.
* An account whose login or payment history fails is named under "Not read" and left out of the total, never 0;
  the run then ends failed so the watcher sees it.
* Checked 10 Dec 2026: MAIN Nov 2026 = 30 payouts, 12,35,291.89 (prepaid 8,79,071.17, postpaid 3,56,220.72),
  the same as the portal's own Payment Summary for 1-30 Nov.
* Dashboard keys: `myntra_payment` (month, accounts, failed), `run_myntra_payment`.
* **Rust shadow** (14 Dec 2026, `rust/docs/myntra.md`): the run records the payouts as read and its answers
  (`output/shadow/myntra-payment/bundle.json`, `MYNTRA_SHADOW`, on); the prebuilt Rust `edots-ops` reruns the month
  and the message on them and compares. It sends nothing and never fails the run; the public log shows counts only.
