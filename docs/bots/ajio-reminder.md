# AJIO SLA reminder - `python run.py ajio-reminder`

**When**: 2:30 PM daily, 30 minutes before AJIO's 3 PM SLA (owner, 31 Dec 2026). On demand: `/ajioreminder`, Menu > AJIO TAT > Not processed now, the dashboard.

**Result**: a Telegram message only when an AJIO order whose SLA is today or passed is not processed yet; nothing is written anywhere.

* OMSGuru's order list, the last `SLA_ORDER_DAYS` (8) order days, AJIO's channels (`AJIO_CHANNEL_IDS`). Not processed = New / Pending / Processing /
  Packed (not ready to ship). Read live, about 15 seconds; the run needs 1 to 2 minutes, so the message comes at about 2:32 PM.
* The SLA is OMSGuru's SLA Date of the order; without one, the TAT rule's (before 10 AM the same day, from 10 AM the next, at 3 PM).
* The message: how many orders and pieces, the minutes left, the penalty if they are not packed that day (Rs 150 a piece), older ones still open,
  then each order with SKU and order time (in an attached Excel when they do not fit).
* It is apart from the 6 PM TAT run (`ajio-tat`): no master, ticket or form is touched.
