# Myntra SPF master — `python run.py myntra-spf`

**When**: 10 AM the master, on the report jobs the 9 AM `reports` batch asks for; nothing is asked of Myntra here
(owner, 14 Dec 2026: a window the batch did not make is named and left out) (the 30-day orders,
returns 12 and delivery 84 jobs are the same; since 16 Nov 2026 the 7 AM `--request` run is dropped, by hand only).
The older order window (31-60 days) and the SJIT returns report (70) windows are asked for by the 9 AM reports batch too
(owner, 9 Dec 2026: the master only reuses them; asking for them itself cost up to 40 minutes of report cooldowns a day).
On demand: `/myntraspf`. Test run: `--no-upload` (master kept in `output/myntra_spf`) posts **nothing** on the
portal, whatever the switches say (`pipeline.Posting`, decided once per run, 12 Dec 2026). The live switches
`MYNTRA_SPF_TICKETS`, `MYNTRA_SPF_SJIT_TICKETS`, `MYNTRA_SPF_DISPUTE`, `MYNTRA_SPF_REPLY` are yes/no flags (`1`,
`true`, `yes`, `on`).

**Result**: `AGENT WORK/SPF CLAIMS/MYNTRA SPF MASTER.xlsx` (PPMP) and, its own file, `MYNTRA SJIT SPF MASTER.xlsx`
(SJIT / FBM, below); the PPMP master found by name (`core/drive.py` `spf_master`; owner,
24 Nov 2026: the final master is kept only there; the hand inputs stay in `SPF/MYNTRA/input`,
`MYNTRA_SPF_FOLDER_ID`), sheets SUMMARY + MAIN / DBCC / FMCC (+ RETURN IN TRANSIT); claim aging per SPF POLICY v5
(formulas). **The bot's own data** (owner, 9 Dec 2026: no DATE SUMMARY / CLAIM TAT / TICKETS / INPUT LOG sheets in the
masters): the TICKETS (every recent / open claim, PICKUP CHECK, replies) and INPUT LOG (every report read) sheets are in
`AGENT WORK/SPF CLAIMS/MYNTRA SPF BOT DATA.xlsx` (`engine.DATA`) and `MYNTRA SJIT SPF BOT DATA.xlsx`, downloaded and
uploaded with the masters each run. The bot reads them back on the next run; while a data file is not on Drive yet,
the old master's sheets are read once (`engine._data_book`).

* Rules: the hand-run tool `SPF/MYNTRA/main.py` as `engine.py` (only its folder `MYNTRA_SPF_DIR`
  and an `OMS_RESULTS` hook added). The previous master is the base: rows update, never duplicate.
* Inputs: Myntra returns / delivery (last 30 days) and orders (last 60 days, 30-day jobs) per
  account; **payments of the last `MYNTRA_SPF_PAY_DAYS` (150) per account, downloaded by the bot**
  (`payments.py`, the QUIRY payment export tool's method: every payout + its line CSV; Myntra's
  broken detail links are probed, repaired or replaced by the breakup API); ERP GRN + dispatch;
  from Drive `SPF/MYNTRA/input`: Ticket1 and older payment exports per account (by hand, optional), MANUAL RETURN, LEGACY MASTER. The courier POD sheet comes from Drive
  `AGENT WORK/RETURN PODS/MYNTRA RETURN PICKUP POD.xlsx` (owner, 9 Dec 2026; no longer a copy in the input folder)
  -> PICKUP POD / RETURN POD / RETURN POD DATE, the last columns, refreshed every run. When it cannot be read the
  columns keep their old values, it is named on Telegram and no claim or dispute goes out that day. The sheet is
  known by its headers Tracking ID / DATE / TYPE (sheets RETURN and PICKUP). Until 9 Dec 2026 a `Source File` column
  was required too, which this sheet does not have: the POD columns were not refreshed (on 9 Dec, 2,771 returns showed
  RETURN POD = NO with a courier return POD on the sheet; about 7,000 rows were wrong in all).
* **RETURN IN TRANSIT sheet** (owner, 24 Nov 2026: **the portal decides the sheet**): every return
  the portal has not delivered back to us (no `deliver_to_seller_date`, no "Delivered" in the status;
  received in ERP / OMSGuru, SPF paid or with no portal status all the same), whatever its age, is
  on its own sheet of the master: all three accounts, ACCOUNT as the last column, same columns and
  formulas as the account sheets. MAIN / DBCC / FMCC hold only what the portal marks delivered. A
  row moves to its account sheet on the first run after the portal marks it delivered (until 24 Nov
  2026 a received or settled return went to the account sheet too). **RETURN MONTH**: the delivery
  month on the account sheets, the return / RTO created month on the in-transit sheet (until 24 Nov
  2026 always the created month); the SUMMARY months follow it.
  SUMMARY stays one: every figure counts both sheets, plus an IN TRANSIT column. Claims, OMSGuru checks and the stats read both (`engine.master_rows`). Until
  30 Oct 2026 only the young ones (< 60 days) were set aside, on the hidden `YOUNG IN TRANSIT`
  sheet (still read once, then gone).
* **SPF tickets from the portal**: every run reads each account's SPF tickets (all statuses,
  `api/spf/v2/getTickets`) as one more ticket report, so TICKET ID / STATUS follow the portal
  without a hand-dropped Ticket1 (a rejection reason from Ticket1 is kept).
* **Claims waiting on our reply** (`AWAITING_SELLER_RESPONSE`, closed by Myntra after 4 days):
  every run reads Myntra's last message and picks a reply as the QUIRY SPF bulk reply tool does
  (label / proof / delivered / working-on-it rules, else a status request); not when we replied
  last. Sent (portal `updateClaim`, as its Edit screen) only with the repo variable
  `MYNTRA_SPF_REPLY=1`; otherwise the Telegram notes list what would be sent.
* **Disputes on rejected claims** (owner's rule, 4 Nov 2026: a claim stays alive until the return is
  received or the SPF is paid): a REJECT ticket is disputed when its master row has no FINAL RETURN
  STATUS or only Payment Received (OMSGuru results of this run included), no courier RETURN POD, is a worked order, was not
  replaced by a newer ticket. It is disputed on the first run after the rejection (owner, 9 Dec 2026: MAIN
  10817620 was rejected "Not_Eligible_ticket_raised_within_60_days_TAT" on 8 Dec, the bot then waited 7 days,
  the owner disputed it by hand and it was approved); `MYNTRA_SPF_DISPUTE_DAYS` (default 0) can set a wait. As the
  portal's Open Dispute box: `api/spf/createFwTicket`, reason Others; the claim turns AWAITING_AGENT_RESPONSE. A
  60-day TAT rejection gets a comment saying it was raised past day 60, the rest the "not received, no proof of
  delivery" comment.
* **"Not_Eligible_Item_not_picked_by_Myntra" rejections** (owner, 9 Dec 2026; MAIN 10791077): the claim's
  `trackingId` (the forward AWB, often an order not on the master at all) is tracked on the courier's site
  (`awb_tracker`; all Myntra AWBs, MYSP / MYSC / MYEC / MYEP, are tracked on Ekart, which keeps a few months of history). A pickup scan
  (`PickupReceived` / `pickup from seller`) -> the dispute is opened with that scan in its comment. No pickup scan
  (e.g. NotPicked, then RTO) -> no dispute, TICKETS `PICKUP CHECK` = NOT PICKED BY MYNTRA and the master row's
  empty MANUAL RETURN STATUS = "Return Received (Not picked by Myntra)" (so FINAL RETURN STATUS = Return
  Received). No tracking -> nothing changes, named on Telegram. Checked once per ticket (PICKUP CHECK is kept). Every
  one due is opened (owner's rule, no cap), none when a source was not read. Live only with the
  repo variable `MYNTRA_SPF_DISPUTE=1`; otherwise the notes count them. The bot never closes a ticket.
  A REJECT claim that already has a dispute (`fwTicketId`, rejected again after it) is not disputed again: the
  portal takes no second one (createFwTicket failed on the same 3 FMCC claims daily until 17 Nov 2026); it is
  named on Telegram for Partner Support and stays alive. Payment history pages are asked again on Myntra's
  own 5xx / timeout (3 tries, waits 15, 30 s; DBCC's page 1 got a 504 on 17 Nov 2026).
  Delayed Returns claims are disputed at any age with `MYNTRA_SPF_DISPUTE_DELAYED=1` (owner's rule, 4 Nov 2026),
  also those rejected as under 120 days, which Myntra may reject again.
* **Auto claims** (`tickets.py`), after the first engine run, on the SPF POLICY v5 timelines:
  * *Return Not Received* (`RTS_ORDER_WAS_NEVER_DELIVERED`): delivered to us per Myntra, not
    received; raised 4 to 7 days after the delivery date (`MYNTRA_SPF_RNR_AFTER_DAYS` /
    `_MAX_DAYS`; policy: within 7 days).
  * *In transit* (`RTS_ORDER_WAS_NEVER_DELIVERED`, description "Return Pending"): in transit or no
    return tracking; raised 63 to 120 days after the return / RTO creation date (61 until 8 Dec 2026: MAIN ticket 10817620, raised on day 61, was rejected "Not_Eligible_ticket_raised_within_60_days_TAT"; owner: 63)
    (`MYNTRA_SPF_DELAY_AFTER_DAYS` / `_MAX_DAYS`). Until 30 Oct 2026 these were *Delayed Returns*
    (`DELAYED_DELIVERED_RETURN`): Myntra rejected all 906 ("Not_eligible_tat_less_than_120_days"),
    while 83 in-transit returns claimed as Return Not Received were paid / accepted. One claim per
    order line, so the category matters. `MYNTRA_SPF_TRANSIT_CATEGORY=DELAYED` brings the old one back.
  * Only rows with no ticket (master TICKET ID or any portal ticket for the order line - the
    policy allows one claim per order and treats repeats as fraud), a FINAL RETURN STATUS that is
    blank or **Payment Received** (`pipeline.resolved`; owner, 24 Nov 2026: an order paid out with no
    return debit yet is still claimed, disputed and checked in OMSGuru, also CLAIM STATUS on the
    sheet; Return Received / SPF Paid / SPF Accepted are never claimed; OMSGuru received results of
    this run included), PPMP (not SJIT / FBM) and no courier RETURN
    POD. An account whose portal tickets could not be read gets no claims.
  * Raised like the portal's bulk upload: an xlsx with one `OrderId` column (order line ids, max
    500) put on the claims blob store (`file-manager/getUploadToken/spfJob`), then
    `api/spf/createRnrBulkTickets`. The rows show TICKET ID `BOT JOB <job id>` / STATUS
    `RAISED BY BOT` until the real ticket comes in on the next run.
    A claim upload whose answer is lost (a gateway 504, "timed out": `PortalUnsure`) is never sent again: its order
    lines are read back from the ticket list like the raised ones, the report names how many have their ticket, and
    the next run checks the portal before claiming the rest (SJIT: BOT RESULT `DUE, SENT, ANSWER LOST`).
  * Live only with the repo variable `MYNTRA_SPF_TICKETS=1`; otherwise the report only counts
    the claims due. At most `MYNTRA_SPF_TICKET_MAX` (500) per account and category per run.
* **SJIT / FBM in-transit claims** (owner, 25 Nov 2026; `tickets.py` `raise_sjit_claims`). Myntra's new SJIT SPF
  tool (Support > Seller Protection Fund > Create New Claim > SJIT; tickets raised through the old ticketing portal
  are not considered after 30 Nov 2026) takes claims per item, by **Fact Core Item ID** = the `core_item_id` of the
  `SJIT_Customer_Returns_Report` (70, `partnerType SJIT`). That report holds the SJIT lines that the Seller Returns
  Report calls `FBM` (MAIN, 1-23 Nov 2026: 429 of them, matched on order line; its PPMP lines carry no core id).
  * Report 70 covers returns / RTOs created `MYNTRA_SPF_SJIT_AFTER_DAYS` 63 to `MYNTRA_SPF_SJIT_REPORT_MAX_DAYS` 120
    days ago (asked for by the 9 AM reports batch). An item seen there once stays on the SJIT master and is a candidate again
    every run (`sjit_master.previous_items`) up to `MYNTRA_SPF_SJIT_MAX_DAYS` (238) days after its return, so an item
    whose GRN window opens after the report's 120 days is still claimed; an RTO's day is `order_rto_date`, its `return_created_date` is
    1970-01-01). The file goes to `<work>/sjit/<account>`, never into the engine's input. A refused request is
    named and skipped, never retried into the run.
  * Not claimed: an item with an SJIT claim (`getTickets?modelType=SJIT`, its `factCoreId` / order line), or whose
    order line has a ticket, is received / settled or has a courier POD on the master. An account whose SJIT claims
    could not be read gets none, and none at all while ERP or OMSGuru was not read.
  * **Only returns still in transit** (owner, 26 Nov 2026: "jo return intransit he or return received me nai he usko
    hi claim karna tha"): the item's order line must be in transit on the PPMP master (`tickets.candidates`
    `transit`: no `deliver_to_seller_date`, `status` not Ret Delivered / Delivered, not received / settled, no
    ticket, no POD). Anything else, or a line not on the master, is `NOT IN TRANSIT (BACK / RECEIVED)` on the SJIT
    master. Why: the SJIT tool still says `SHIPPED` for returns already delivered back (Ret Delivered, return_status
    RIS / RL / RRC); trusting it alone raised 903 claims on 26 Nov 2026 (jobs 156760050 / 156760051) on returns
    that had come back, against 10 really in transit.
  * Each candidate is looked up live (`fetchNewClaimSJIT?factCoreId`): claimed only while `itemStatus` is
    `SHIPPED` (out of Myntra's warehouse: the return never came back; `STORED` = back in stock) and no claim is on
    it, **and its GRN (inward) date was 182 to 238 days ago** (`sjit_grn_window`; owner, 9 Dec 2026). Myntra counts
    ticket date - GRN date and takes 180 to 240 days: of 906 SJIT claims raised 25-30 Nov 2026, 819 were rejected
    "Not_Eligible_Type3_TAT_within_180_days" and 2 "Type3_TAT_beyond_240_days" (2 days of margin, as PPMP 60 -> 63).
    The date is the lookup's `inwardDate` (the claim page's `grnDate` is the same); none -> `NO GRN DATE`, not
    claimed. BOT RESULT `GRN UNDER 182 DAYS` / `GRN OVER 238 DAYS` names the others. A lookup that fails is not
    claimed. At most `MYNTRA_SPF_SJIT_CHECK_MAX` (1000) lookups per account a run.
  * Raised as the tool's bulk upload: an xlsx with one `FactCoreId` column (max 500) on the claims blob store, then
    `createRnrBulkTickets` with `modelType SJIT`, category `STN_GRN_AT_WAREHOUSE_NOT_SETTLED_NOR_RETURNED` (not
    settled nor returned; `MYNTRA_SPF_SJIT_CATEGORY` may name `INWARD_REJECTIONS_DELAY_IN_RETURNS` or
    `SHORTAGE_IN_RSTN`, the tool's other two), description "Return Pending: ...".
  * Live only with the repo variable `MYNTRA_SPF_SJIT_TICKETS=1` (its own switch: the category is new and a
    rejected claim cannot be raised again; set on 25 Nov 2026, also in the three `.env` copies); otherwise the
    report counts the items due. `MYNTRA_SPF_SJIT_CATEGORY` (repo variable, unset) changes the category. Dry run on MAIN, 25 Nov 2026
    (younger window, only a 1-23 Nov report on hand): 47 of 60 checked still out of stock.
  * **Sale paid out, no return** (owner, 9 Dec 2026): an order line whose FINAL RETURN STATUS is Payment Received gets
    no SJIT claim: Myntra rejects it "Not_Eligible_Cx_dint_return_the_item_forward_settled" /
    "Not_OK_Forward_Settlement_Completed_Reverse_Settlement_Not_Completed" (83 of the 906; their disputes were
    rejected again). PPMP returns paid out are still claimed (owner, 24 Nov 2026).
  * **Disputes on SJIT claims rejected under 180 days** (`tickets.sjit_tat_disputes`; a rejected item cannot be
    claimed again): once the item's GRN is 182 to 238 days old, it is still `SHIPPED` and the claim has no dispute,
    the dispute is opened (comment: the GRN date, its age, not returned nor settled). Live with `MYNTRA_SPF_DISPUTE=1`.
    On 9 Dec 2026 none of the 819 was old enough; the first reach 182 days about 27 Jan 2027.
  * **The SJIT / FBM rows are not on the PPMP master** (owner, 9 Dec 2026: they have their own master). The engine
    keeps them in `MYNTRA SPF BOT DATA.xlsx` (sheets MAIN / DBCC / FMCC / RETURN IN TRANSIT, the master's layout;
    `engine.write_row_sheets`, read back by `read_old_master`), and the SJIT master and the SJIT claim checks read
    them from there (`engine.all_master_rows`, `sjit_master.build`). They stay NON ELIGIBLE and out of the summaries.
  * **Their own file, laid out like the PPMP master** (owner, 25 Nov 2026: "alag master sheet ... same me mat karo",
    "MYNTRA SPF MASTER iske jaise same chahiye"): `AGENT WORK/SPF CLAIMS/MYNTRA SJIT SPF MASTER.xlsx`
    (`sjit_master.py`), rebuilt after the PPMP master's last engine run, on the previous SJIT master from Drive (made
    by the bot with the owner's OAuth; the bot owns it, an edit on Drive is not kept). Its rows are the PPMP
    master's SJIT / FBM rows, every engine column as there (order amount, settlement, return debit, SPF paid, UTR,
    PODs), with CLAIM STATUS (CLAIM DONE / ELIGIBLE / UPCOMING CLAIM / NON ELIGIBLE), CLAIM TYPE ("SJIT: ..."),
    TICKET ID, CLAIM TAT, STATUS, REJECTION REASON from the SJIT claims, and FACT CORE ITEM ID, MYNTRA STOCK, LAST
    CHECKED, BOT RESULT, BOT JOB at the end; an item of the SJIT returns report the master does not have yet gets a
    short row (kept on later runs). Sheets as in the PPMP master: SUMMARY (account x return month, its columns),
    MAIN / DBCC / FMCC (+ an account with SJIT data not in the engine's SHEETS), RETURN IN TRANSIT; TICKETS (the SJIT
    claims, the PPMP TICKETS columns + FACT CORE ITEM ID) and INPUT LOG (the SJIT returns reports read) are in
    `MYNTRA SJIT SPF BOT DATA.xlsx` next to it; yellow headers, SUBTOTAL row, frozen panes and filters as there.
    Figures are values (the PPMP master's are COUNTIFS formulas). An item's core id is learnt from the SJIT returns
    report (only the 61-120 day window each run) and kept from the previous file; older rows have none (BOT
    RESULT "NO FACT CORE ID"). Rebuilt 25 Nov 2026: MAIN 5,667 + DBCC 122 + in transit 226 rows, the same as the
    PPMP master's SJIT / FBM rows; 7 CLAIM DONE (tickets of the old route).
* A formula linking another workbook (e.g. `=VLOOKUP(G5,[1]Orders!$E:$F,2,)` pasted into a
  yellow column) reads as empty: written back it made Excel repair the file on every open.
* **Return received**: ERP GRN, then **OMSGuru** (only rows whose FINAL RETURN STATUS is blank or Payment Received,
  created in the last 180 days, matched on AWBs / store order id: "Return Received OMSGuru" or the
  current status), then the manual sheet. The engine runs twice (before and after OMSGuru).
* **Missing ORDER AMOUNT**: the daily order window is 60 days, so older returns had no order
  value (18 Oct: MAIN 4,306, DBCC 1,544, FMCC 177). Each run works out, from the master, the
  calendar months of order reports those returns need (45 days before each return up to it,
  `MYNTRA_SPF_ORDER_LOOKBACK`) and fetches them: a report already on the portal is only
  downloaded; since 15 Dec 2026 the 9 AM `reports` batch asks for at most `MYNTRA_SPF_OLD_ORDERS_NEW` (1) new one per
  account a day (the orders cooldown waited out there), and a later run downloads the finished job. The rest,
  refusals and jobs still running are left to the next runs (named in the notes), so they never
  hold up the run (19 Oct: 3 per run with retries and 45-minute waits ran past the 150-minute
  job limit). A value once filled stays in the master.
* **SJIT and FBM orders are not worked on the sheets** (`NOT_WORKED_MODELS`; their in-transit claims: above): their rows stay on the sheets,
  but CLAIM STATUS is always NON ELIGIBLE, OMSGuru does not check them, and the summaries and the
  dashboard leave them out. A row with a blank `model` from a warehouse that is not one of ours
  (ours = the warehouses with PPMP orders: 46148, 24504, 50829, 56765) is marked `FBM` (Myntra
  warehouses 28 / 36 / 81 serve both SJIT and FBM, so the warehouse alone cannot tell).
* **"To claim now" on the dashboard is only what is due and has no ticket** (`pipeline.claim_to_show`, 29 Dec 2026): the master's ELIGIBLE also holds
  returns Myntra delivered in the last 3 days, which the warehouse may still book in, and those 60 to 62 days on their way. The bot raises both by
  itself on their day (4th / 63rd), so the dashboard shows them apart as "Just back or nearly due" (`WAITING`). The master's own column is unchanged.
* **EXIM is not in the master** (`engine.SHEETS` = MAIN, DBCC, FMCC): the dashboard's claims page names it as left out
  (`left_out`) instead of showing its returns as 0 (25 Dec 2026). Its returns are checked by `return-recon` only. Taking it in
  means a new sheet in the owner's master and claims raised for a fourth account: the owner's word is needed.
* 18 Oct: 47,502 to 52,772 rows; GRN 2,011 received; OMSGuru 5,969 checked, 447 received.
  Without SJIT / FBM: MAIN 915 open (was 5,340), 69 eligible (was 435); OMSGuru checks 1,553.

**Later**: SJIT claims on the TICKETS sheet (their claim page call is not captured yet); the SJIT Shortage in
RSTN and Inward Rejections claims (need the RSTN / inward reports matched to what we received).

**No claim on a guess**: when the ERP or OMSGuru could not be read, no SPF claim is raised that run and the report names the source (a received return could look lost). An account whose portal reports failed gets no claim that run, and neither does a return whose OMSGuru lookup failed.

* **Notes on Telegram** (11 Dec 2026): `SPF disputes: n opened of m due` counts only claims the portal still takes a
  dispute for (a claim rejected again after its one dispute is named on its own line, not as due). A SJIT returns
  report the portal did not give names the portal's reason. A Myntra outage (503 / 504) is named as the portal down,
  not "logged out", after the call was asked again three times.
