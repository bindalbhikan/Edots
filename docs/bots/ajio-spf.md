# AJIO SPF — `python run.py ajio-spf`

**When**: 10 AM daily (9 AM until 14 Dec 2026), after the 9 AM `reports` batch saved its returns and credit note
reports. Wed + Sat the full run (tickets + replies); the other days
`--disputes` (master + only the delivery disputes due, inside AJIO's 7-day TAT). On demand: `/ajiospf` (live) or
`/ajiospf dry`. The day is enforced in the code (`pipeline.run_mode`, 12 Dec 2026): a full run started on any other
day than Wednesday or Saturday in India (Telegram, a manual dispatch, the agent) runs as `--disputes`.

**Result**: `AGENT WORK/SPF CLAIMS/AJIO MASTER.xlsx`, found by name (`core/drive.py` `spf_master`; owner,
24 Nov 2026: the final master is kept only there, `SPF_MASTER_DRIVE_FILE_ID` is no longer used). The hand inputs
stay in Drive `SPF/AJIO` (`SPF_MANUAL_DRIVE_FILE_ID`, `SPF_OMS_DRIVE_FILE_ID`).

1. **Fetch**: the AJIO RTV and credit note reports the 9 AM `reports` batch saved in Drive `AGENT WORK/AJIO/DAILY
   REPORTS` (same windows: `rtv_start`, `cn_start`; nothing asked of AJIO here since 15 Dec 2026, owner; waited for up
   to `REPORTS_WAIT_MINUTES`, 30; days the batch did not save make the run post nothing and are named), the SPF
   tickets, ERP GRN and dispatch, SRM ledger, the manual register (Drive). AJIO sends the returns of its newer listings with an
   empty SELLER SKU (29 Dec 2026: 29 since 7 Dec): the batch's order reports name them by JioCode (`save_sku_names`,
   `master_engine.sku_namer`), before any line is compared. When those reports cannot be read the SKU stays empty and the run goes on.
2. **Build**: the hand-run master script (`master_engine.py`, unchanged). Return received:
   **ERP GRN first** ("Return Received ERP"), **then OMSGuru** for the returns still open (live
   order lookups give a return sheet the script reads), **then the manual register**.
3. **Raise** SPF tickets for returns past a claim threshold (`claims.py`: dispute 5 to 365 days,
   not delivered 60 to 90 days); **follow up** where AJIO answered (`followup.py`, Gemini drafts).
4. **Publish**: master to Drive, actions file + summary to Telegram.

**Sheets** (owner, 24 Nov 2026: **the portal decides the sheet**): RETURN DELIVERED holds only the
returns AJIO marks delivered to us (a Return Delivered Date, 3PL "Return Delivered", or Return Status
RETURN_DELIVERED / RETURN_PROCESSED / CREDIT_NOTE_CREATED; `master_engine.delivered_to_us`); every
other return (in transit, cancelled, no status, received in ERP / OMSGuru or paid all the same) is on
RETURN IN TRANSIT and moves over on the run after AJIO marks it delivered (until 24 Nov 2026 a
received return sat on RETURN DELIVERED). **RETURN MONTH** (a formula column): the delivery month
(Return Delivered Date, else the Delivery Challan Date AGE counts from) for a delivered return, the
Return Created Date month otherwise; SUMMARY's months match on it (until 24 Nov 2026 by created date).
A paid return (G4, Payment Done) is still claimed (`claims.py`); only a received one is not. A return in transit with Return QTY 0, no
Return Status, no challan and no IC was called off, so no parcel exists: NON ELIGIBLE, never a ticket (`claims.no_piece`, 25 Dec 2026: 6
stood as ELIGIBLE). A 0 with any of these is a real return (10 in transit that day) and stays claimable.
The values saved with the formulas (what a phone or a Drive preview shows) are worked out again after the pickups and the tickets are written
(`master_engine.resave`).

**What counts as open** (25 Dec 2026, `claims.where`; dashboard and Telegram): a return not received is one of four. *Delivered
per AJIO, not with us* (the RETURN DELIVERED sheet; the same pieces as `return-recon`'s AJIO list) and *on its way* are open.
*Settled* (AJIO paid the sale and took nothing back, "Payment Done") and *called off* (the return or its pickup was cancelled and AJIO took no money back)
are not: no parcel comes. Until then all four were shown as "returns still open", about a third too many.
Since 29 Dec 2026 an RTO the courier never took from us (Return Type RTO, COURIER PICKUP "NOT PICKED UP", `claims.never_left`) is *called off* too, whatever
AJIO's return status says: no parcel left, so none was delivered back (3 stood as delivered and not received, 2 as on their way). CLAIM TYPE and the SUMMARY
follow the same rule: a cancelled pickup, no piece or never left = RETURN CANCELLED. Until then SUMMARY counted 49 returns with a cancelled pickup or no
piece as IN TRANSIT (413, the dashboard 364). A return AJIO calls delivered though its courier cancelled the pickup stays NOT RECEIVED: AJIO took the money.
**The money taken back decides over a cancelled pickup** (29 Dec 2026, `claims.comes_back`): AJIO books the IC only for a return that happens, and a
cancelled pickup is made again, with a new AWB or the same one. Of 219 returns with a cancelled pickup and an IC 189 had come back and 28 were of the last
three weeks (the couriers had 18 of those moving); without an IC 5 of 122 ever came. So such a return is *on its way* / RETURN IN TRANSIT (28 stood as
RETURN CANCELLED), and the payment reconciliation and the orders master no longer call it "Not Picked Up".

**Master sheets** (owner, 9 Dec 2026): RETURN DELIVERED, RETURN IN TRANSIT, SUMMARY only; no CLAIM TAT. The bot's own
INPUT LOG (every report read; the next run's returns report starts where it ends) and SPF BOT LOG (every ticket and
reply posted) are in `AGENT WORK/SPF CLAIMS/AJIO SPF BOT DATA.xlsx` (`master_engine.SOURCE_DATA`), downloaded and
uploaded with the master. While that file is not on Drive yet, the master's old sheets are read once.

**SRM ledger types** (owner, 9 Dec 2026): AB contra (ledger adjustment), G4 sale, IC return, KG GST held against a
sale (negative = released), KP payment received, ZK portal expenses. **G4 PAYMENT counts only cleared G4 lines**
(CLEARINGDOCUMENTDATE, paid in a KP payout run): a G4 only posted is a sale not paid yet, and an older amount on the
row is cleared; a clearing date still to come (AJIO's next payout) is not paid yet (`paid_out`). So FINAL RETURN STATUS "Payment Done" (G4 paid, no IC) means AJIO really paid: on 9 Dec 2026 it was
163 returns, not 340 (177 had a G4 posted, unpaid). IC REVERSE counts as soon as it is posted.
**A return's own part of the G4** (25 Dec 2026, `own_payment`): one G4 pays an invoice of several items, and the items the customer kept are not
in the master, so 186 returns also carried their sale. More than the item's value (Credit Note Value, else FWD B2B Invoice Amt) is cut to it.
**SUMMARY's claim columns** (25 Dec 2026): CLAIM DONE counts real tickets, not "Unable To Raise Ticket" (typed by the team; the bot still raises
nothing there). SPF PAID AMT is the G4 of returns with a ticket that are Payment Done: the ledger has no claim payment of its own, so a claim AJIO
paid is a sale it paid and took nothing back of. Before, it was every return's G4 less IC, two different months' money.

`SPF_DRY_RUN=1` (default) lists instead of posting; only an explicit 0 posts. Any failed source turns
the run into a dry run; per-run caps (`MAX_RAISE_PER_RUN`, `MAX_REPLIES_PER_RUN`); a failed "ticket
already exists?" check skips that ticket.

**One ticket per return item, each on its own** (12 Dec 2026): an item a ticket already claims (its return item id, JIO
code or seller SKU on the ticket; a ticket that names no item covers the whole return) is left; one item's failure
never stops the others; every ticket made is recorded and written on its own item's master row, so the next run
claims only the items still without one (result `created n, failed m: ...`).

**Courier pickup check speed** (13 Dec 2026: the check took 57 of the run's 74 minutes, 36 of 51 on 1 Dec, and grew
with every open return; `pickup.plan`): an AWB whose courier answer cannot change any more is not tracked again and its
master cells stay as they are. Left out: a return AWB the courier settled (picked up and delivered / RTO, or cancelled when the
return is older than 60 days and AJIO took no money back; until 29 Dec 2026 every cancelled one, so a later pickup was never seen);
a forward AWB marked delivered, returned to origin or cancelled; a forward AWB the courier did not know, and the return
AWB of a return older than 60 days it did not know, are tried again once a week (each AWB on its own weekday). Such a
return still gets COURIER PICKUP from AJIO's 3PL Delivery Status, as a fresh "not found" would. On the 13 Dec master
this tracks about 560 AWBs a day instead of 1,210, with the same COURIER PICKUP on every row. The log names the AWBs
left out by reason and the seconds each courier took (`track_all(timings=)`).

**The courier's word belongs to its AWB** (29 Dec 2026): when AJIO's report gives a return a new Return AWB No, or a later return takes the row over, the
COURIER PICKUP / PICKUP DATE / COURIER STATUS / COURIER UPDATED of the old AWB are cleared and the new one is tracked (`master_engine.COURIER_WORD`).

**An order to bring a parcel back is no pickup** (27 Dec 2026): Blue Dart's "Shipper Instructed To Rto The Shipment" is AJIO's order, no movement. A return whose
scans all come before a pickup (`pickup.never_moved`) is NOT PICKED UP with no PICKUP DATE, though the courier calls it RTO, so it gets no ticket and no
follow-up. Until then such a scan was taken as the pickup: 5 of the 352 open returns marked picked up on 26 Dec, two tickets of one order among them. A row
saved as picked up with that status is asked at the courier again. Tickets already there are not closed or withdrawn by the bot.

**No ticket on a guess**: nothing is posted to AJIO on a run where a source failed, and that includes the courier pickup check and an SPF ticket whose details could not be read (its return would look ticket-free; named on Telegram). A few failed OMSGuru lookups do not stop the run: those return orders get no ticket that run (result `skipped (OMSGuru lookup failed)` in the actions file).
