# Bank match — `python run.py bank-match`

**When**: 7:00 PM IST daily (`bank-match.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`) with `--if-new`: when no
bank file and no payment report changed since the last result, it ends at once and says nothing. By hand: `/bankmatch` (always runs), or
`/bankmatch dry` for a trial that sends and saves nothing.

**Result** (owner, 24 Dec 2026: "compare what each portal says it paid with your Tally bank file"): `AGENT WORK/BANK REMIDANCE/OUTPUT/BANK
MATCH.xlsx` (the same file every run), a short Telegram message with that Excel, and the dashboard's Money > Bank match. It only reads:
no portal is asked for anything, and the owner's files in INPUT are never changed.

## Sources

| Source | What is read |
|---|---|
| Tally bank files, every `.xlsx` in `AGENT WORK/BANK REMIDANCE/INPUT` | the bank ledger's receipts: date, party, voucher, amount. Any file name; the ledger, cost centre and period are read from the sheet itself |
| Myntra PAYMENT REPORT, per account (PORTAL REPORTS) | one payout per UTR: prepaid and postpaid |
| Flipkart PAYMENT REPORT | the lines of every settled sheet added up by NEFT id |
| AJIO PAYMENT REPORT | the ledger's payment lines (`KP`), added up by clearing document |

The payment reports are the ones `portal-reports` saved for the bank files' months and for the month before (its last payouts reach the
bank in the new month). A new month is done by saving its Tally export in INPUT; nothing else.

A receipt belongs to a portal by its party name in Tally (`PARTIES` in `bank.py`). A portal new to Tally has to be added there; until then its
money is under OTHERS.

## The rules (`match.py`)

A payout is **In the bank** when the same portal has a receipt of its amount on the payout date or up to 7 days after it (a weekend, a bank
holiday).

1. The same amount to the paisa first.
2. Then within 0.05% of the amount, 5 paise at least and 1 rupee at most: Flipkart rounds every order line, so its payouts differ by paise.
3. Then one bank entry equal to all open payouts of one day together.

| Result | Meaning |
|---|---|
| In the bank | found |
| Not in the bank | the bank files cover the payout date and the 7 days after it, and it is not there: look for its UTR in the bank statement, then ask the portal |
| Bank file ends too soon | the days it may still come are in no bank file yet; decided when the next month's file is there |
| No payout in the portal's report | money of the portal in the bank that its payment report does not have |
| Not checked, payment report missing | a receipt of a month whose payment report is missing or not whole |

A month of a portal says why it is to be checked (29 Dec 2026, `match.TO_CHECK`; until then only "To check", also beside "Not in bank" 0): a payout is not in
the bank, the bank has money no payout explains, or both.

A voucher with many receipts counts receipt by receipt. When two bank files hold the same days (a month exported twice), the file saved last
is used.

## Never shown wrong

* A bank file whose receipts and payments do not add up to its own "Current Total", or without a period or ledger name, is left out and named.
* A Flipkart report whose payouts do not add up to its own "Net Bank Settlement" is not read, and named.
* A portal with a missing, partial or unreadable payment report in a month has no figure for that month (a dash), only the money received.
* Meesho, Nykaa, Amazon and Snapdeal have no payment report: received, not checked. A Myntra account without one is named.
* Payments from the bank to a portal are not part of the match; the notes say how many there are.
* No figure is taken from the business report: a payout is a bank transfer of many orders, the business report counts orders.

## The Excel

SUMMARY (month and portal; the ALL row is Tally's own total received), TO CHECK (what to look at, the largest first), ALL PAYOUTS (every payout
with its bank entry and the difference), NOTES, SOURCES (the files and their versions, which `--if-new` compares).

**On the dashboard**: key `bank_match` (every month and portal, the 300 largest to check) and `run_bank_match`. A run with `--no-upload` leaves
Drive and the dashboard alone; `--no-telegram` sends nothing.
