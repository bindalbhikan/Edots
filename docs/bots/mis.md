# Monthly MIS — `python run.py mis`

**When**: the 2nd of every month, 11 AM IST (`mis.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand: run the
workflow (optionally with a `day` in the month after the one wanted; `no_telegram` = 1 sends nothing). The rates measured per channel
are in the run's log.

**Result**: one Telegram message, nothing written. Last month against the month before.

* Per channel (OMSGuru order lines by order date, every channel line apart): order value (the
  lines' "Total", Rs, cancelled included), its change, units, cancel %; the sale after cancels.
* **After commission and shipping** (24 Dec 2026, `mis/fees.py`): net per channel at what the portal really charged. The fee check
  (`docs/bots/business-report.md`) saves what every paid order paid out; the MIS finds these orders among OMSGuru's lines of the two
  months (order id or AWB, one line on both sides, the same quantity) and measures on them the commission as % of OMSGuru's order value
  and the rest the portal kept (fixed, shipping and other fees) as Rs per unit. TCS and TDS are credits, not a cost. A channel needs 50
  matched orders. Returns are not taken off: the money of a returned order goes back later.
* OMSGuru's value is not every portal's selling price: Flipkart's and Myntra's hold what the customer pays the portal for delivery (so it
  counts as shipping: the live run of 24 Dec 2026 gave far more per unit than the portal's own fees alone), AJIO's is
  what AJIO pays, after its margin (so its commission is 0, and the message says so).
* A channel without a payment report (Meesho, Nykaa, Amazon, Snapdeal) can take its rates by hand from the `MIS_RATES` repo variable
  (JSON, kept out of the public repo): `{"Meesho": {"commission": 0, "shipping": 70}}`, commission % of the sale after cancels, shipping
  Rs per unit kept; a key covers every channel line starting with it. Channels with neither are named.
* 🧭 a plan for this month from the agent's free model (plan M5), told to use only the numbers
  given and never to invent budgets, targets or causes.
* 20 Oct 2026 (September): Rs 103.71 lakh (+0% on August), 92.99 lakh after cancels, 17,182 units.
