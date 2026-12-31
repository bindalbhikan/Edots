# AJIO dispatch TAT — `python run.py ajio-tat`

**When**: 6:00 PM daily (owner, 25 Nov 2026; was 5:30 PM; OMSGuru window = yesterday + today, `TAT_LOOKBACK_DAYS`). On demand:
`/ajiotat [days]`.

**Result**: one master `AJIO_TAT_MASTER.xlsx` in Drive `AGENT WORK/AJIO/Ajio Daily Order Tat Check Working`
(`TAT_DRIVE_FOLDER_ID`, found by name; a missing one is seeded from the old file
`TAT_DRIVE_FILE_ID` and created with the owner's OAuth token). Orders from 2026-06-01 (rebuilt 20 Oct
2026 with `days=141`), plus 26 hand-added late-May orders (`--orders`).

* **10:10 rule**: orders from yesterday 10:00 to today 10:00 must be processed and picked up today
  (before 10:00: due the order date; from 10:00: the next day).
  Processing is on time when ready (RTS) by the END of the due date; the pickup is due by the
  SLA time that day (Promise Ship Date): **3 PM for every courier, for orders from the evening of 26 Nov 2026** (owner, 31 Dec 2026; read from OMSGuru's SLA Date column; `SLA_FROM`, `SLA_TIME`), before it 12:00 (Xpressbees,
  Blue Dart) / 12:30 (Shadowfax, Delhivery). A parcel ready after it is "Next Day Pickup" that day. Until 29 Oct 2026 processing was held to the
  pickup time too, so an order after 10 AM processed the next afternoon read Late.
* OMSGuru order pages (only orders new or still open) + courier tracking for AWBs whose pickup is
  not confirmed: Process / Pickup status, TAT Result (CORRECT / NOT CORRECT / CHECK / PENDING /
  CANCELLED).
* **Open pickups read again** (owner, 25 Nov 2026): every master order still waiting for pickup from the last
  `TRACK_DAYS` (15) days but before the OMSGuru window is read from OMSGuru again each run (`open_before`, at most
  `TAT_OPEN_RECHECK_CAP` 300). Before, only yesterday + today were read, so an order cancelled after packing (OMSGuru
  `Cancel Init` -> `Cancelled Return Received`) kept showing as pickup pending and got ticket follow-ups (25 Nov: 6 of
  the 10 pickup pending AWBs).
* **Cancelled after it was processed, never picked up** (`cancelled_unpicked`, owner, 25 Nov 2026), a same-day cancel
  too (invoiced, cancelled that day before ready to ship: no RTS time): never in pickup pending, the Telegram message,
  its Excel or the pickup form. A courier site saying CANCELLED with no pickup scan counts as not picked. It gets the courier pickup ticket once (when it has none and the
  courier's site says not picked), never a follow-up, and that ticket is not reported on Telegram (only logged).
* **Called back before any pickup** (`called_back`, 27 Dec 2026): Blue Dart's "Shipper Instructed To Rto The Shipment" is AJIO's order to bring the parcel
  back, no movement. With no pickup scan before it the parcel never left us: Courier Status CANCELLED, Pickup Status Cancelled, no pickup time, no pickup
  ticket and no follow-up ("courier: called back"). Until then that scan was the pickup time, and the parcel read picked up Late. A time already in the
  master goes when the parcel is tracked again; one before the order to bring it back (AJIO's own Pickup Timestamp) stands.
* **ERP label print**: `Label Printed` / `ERP Label Time` / `ERP Label By` from ERP report 62
  (portal AJIO; its "Order ID" is the AWB), read from the window start (a week at least); the first
  print counts. 18 Oct: 3,104 of 3,286 orders matched.
* **OMSGuru list limit**: the order list stops at ~3,000 orders (10 pages) whatever the filter, so
  windows are listed 7 days at a time (`LIST_DAYS`), a piece near the limit split in two.
* **AJIO order report** (Seller Central Dropship report, `AJIO_USERNAME`): for orders still missing
  them, `Cust Order No` (AJIO's FN... / EX... number, matched on Order ID = seller order) and
  `Pickup Time` from its "Pickup Timestamp" where courier tracking gave none. Couriers keep no
  history after a few months and OMSGuru logs no pickup; on 1,512 Sep-Oct orders the AJIO time
  equals the courier pickup scan. An order OMSGuru shows In Transit / Delivered / returned with no
  pickup time at all is Picked (Time N/A) -> CHECK.
* **`--orders`** (workflow input `orders`): add hand-picked orders whatever their date - FN / EX
  numbers (via the AJIO report, last 180 days), seller order numbers, invoices or AWBs. An order already in the master as picked up is asked at
  its courier again, which puts a wrong pickup right.
* The saved master is tested as a zip before upload (a local run from G: once uploaded a damaged
  file).
* Telegram: TAT table, then the **courier scorecard**, then pickups pending. The scorecard: per
  courier, orders of the last 7 complete order days (every deadline passed, i.e. up to the day
  before yesterday at the 5:30 PM run), late pickups (after the deadline or still waiting past it),
  on-time % and the last day's %; that day's NOT CORRECT split into our side (processing late) and
  the courier's (pickup late); an alert for a courier under `COURIER_ALERT_PCT` (70) % on time
  `COURIER_ALERT_DAYS` (3) days in a row (days with 5+ orders); 2 lines from the agent's free
  model (left out when it is not available). Pickups pending: a ready-to-copy mail with the AWB
  table when it fits in one message; with more AWBs the mail comes alone and every AWB (courier,
  Over / Due, order time, RTS, deadline) is in the attached `AJIO_pickup_pending_*.xlsx`.
* Dashboard (`ajio_tat`): the last 45 order days without cancelled orders, the month by courier, and every parcel that waits.
  Each day counts `correct`, `not_correct`, `pending` and, of the not correct ones, `ours` (packed late by us, the scorecard's
  rule); the rest is the courier's late pickup. What is left up to `orders` was picked up without a known time (`no_time`). `same_day` (25 Dec 2026): picked
  up on the due day at any hour. AJIO's time was 12:00 / 12:30 (3 PM from 27 Nov 2026) and the couriers often come after it, so the page shows both.
* **Never packed and cancelled** (OMSGuru Return Init / cancelled, no ready to ship, no pickup): Process and Pickup Status are Cancelled (25 Dec 2026); before,
  such an order stayed Not Processed for good.
* **Delay penalty** (`penalty.py`, owner, 31 Dec 2026; AJIO's mails of 14-17 Dec 2026): from 15 Dec 2026 AJIO charges Rs 150 for a piece not
  picked up on its Promise Ship Date (PSD). **PENALTY RS counts only our own delay (PACKED LATE)**; a piece the courier collected late is no penalty (owner,
  31 Dec 2026) and stands under DISPUTE RS, for when AJIO charges it all the same. PSD = the due day of the 10:10 rule; a piece is late when it was not picked up by the END of that day
  (not the 3 PM SLA time, which is the TAT Result's stricter rule). Checked against AJIO's mail: PSD 15 Dec = 109 pieces, 24 late, Rs 3,600, the same
  here (one of the 24 has no known pickup time). The report's `Estimated Dispatch Date` / `SLA Status` are days later: not the PSD. Pieces come from AJIO's order
  report (`Order Qty` less cancelled), times and tickets from the master. Each late order says why: COURIER LATE (ready before the pickup time), READY AFTER
  PICKUP TIME (ready on the ship date, but after the SLA time), PACKED LATE (ready after the ship date: ours). A pickup without a known time is counted
  apart, never as late. Its own Telegram message after the scorecard (last ship date, month from the 15th, what is still to be collected today) and
  `AJIO DELAY PENALTY.xlsx` next to the master: DAYS, and ORDERS (every late order with ready / due / pickup time and ticket ids, to send to AJIO).
  Days older than AJIO's report (about 30 days) stay as they were; without the report nothing is counted, and the message says so.
* **SLA reminder** (`reminder.py`, `python run.py ajio-reminder`, owner, 31 Dec 2026): 2:30 PM daily, 30 minutes before the 3 PM SLA, its own page:
  [ajio-reminder.md](ajio-reminder.md).
* **Pickup tickets** (on by default, `AJIO_PICKUP_TICKETS`): ONE AJIO "pickup not done" ticket per
  courier (since 27 Oct 2026; 23-26 Oct it was one per order, 317 tickets), every order of that
  courier's pickup pending list (Over and Due alike; `TICKET_ONLY_OVER=1` goes back to orders
  `TICKET_GRACE_HOURS` past the deadline) on its own "Order ID ... - AWB ..." line, when the AJIO
  report and the courier's site show no pickup; the same orders (only Order ID, AWB, Courier) are attached as
  `PICKUP PENDING <COURIER> <dd-mm-yy>.xlsx` (`POST /tickets/<id>/attachments`, multipart "files",
  after the ticket is created; a failed attachment is only logged). `TICKET_BATCH` (50) orders a ticket at most (more =
  "(1/2)", "(2/2)"), `TICKET_CAP` (200) orders a run. Never two tickets for one order: an order with
  any pickup ticket of the last 30 days (one-per-order, or a courier ticket: the next runs read its
  orders back from the description) or a ticket id in the master is not raised again. (27 Oct, the
  first courier run, put 58 orders that had a one-per-order ticket into a courier ticket too; fixed
  the same day.) While some orders of a ticket are still not picked up, the order's latest ticket
  gets one follow-up comment listing them about once a day (22 h apart, `TICKET_FOLLOWUP_HOURS`, as the run's time moves a little). A ticket whose details cannot be read stops all new tickets that run, as its orders would look ticket-free. The ticket report goes to Telegram right after posting, before the master's upload. `TICKET_DELAY_MS` (30) between two ticket calls. The master's Pickup Ticket holds every
  pickup ticket id of the order (old one-per-order and courier tickets, comma separated), filled
  from all pickup tickets of the last 30 days on every run.
* **Pickup form** (after the tickets, `pickup_form.py`): AJIO's Microsoft Form "Seller Pickup Issue",
  one response a day per courier whose parcels the courier's site shows not picked up past their
  pickup deadline: the seller's name (`AJIO_FORM_SELLER`), the main POB's last six digits (`AJIO_POB_IDS`),
  contact (repo variable `AJIO_FORM_CONTACT`), "Pick-up not done", the courier, the date of its oldest such deadline.
  The form's submit address and question ids are the secrets `AJIO_PICKUP_FORM_URL` and
  `AJIO_PICKUP_FORM_QUESTIONS` (`seller=..,pob=..,contact=..,issue=..,courier=..,since=..`); missing, no form goes (named).
  Sent only with `AJIO_PICKUP_FORM=1`, else listed on Telegram as "would send". The couriers sent
  each day are kept in `AJIO_PICKUP_FORMS.json` next to the master (no second form that day); a
  courier goes into that log on Drive before its form is sent and comes off again if the form fails, so
  when the log cannot be read or saved (or `TAT_DRIVE_FOLDER_ID` is not set) no form goes that run.
