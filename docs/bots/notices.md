# Penalties and notices — `python run.py notices`

**When**: 11:00 AM IST daily (`notices.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand:
`/notices` on Telegram, Run on the dashboard, or `--today YYYY-MM-DD`, `--no-upload`, `--no-telegram` on a PC.

**What it is for** (owner, 24 Dec 2026): portal warnings, penalties and rating drops in one place. Read only: it changes
nothing on a portal and raises no claim.

| | AJIO | Flipkart | Myntra (each active account) |
|---|---|---|---|
| Penalties | SRM ledger, up to today | saved monthly payment report; this month's fines (not the charges on orders) from Seller Hub's own list | saved monthly payment reports; this month from its payouts so far |
| Announcements | yes ("AJIO Announcement", by the categories in the seller's profile) | yes (the notification centre, priority 0 and 1) | yes |
| Tier and rating | none: AJIO gives its seller score only to JIT sellers | seller tier and what it is made of | orders fulfilled, returns, cancellations; quarterly stars if the portal gives them; star rating per style |

**Rules** (`money.py`, `standing.py`)

* An amount is positive when the portal took it, negative when it gave it back. The two are shown apart, never netted.
* AJIO's accepted SPF claims come as one sum in its statement ("SPF Claim_Jul'26-Oct'26", first on 28 Dec 2026): a claim paid, no penalty and none given back
  (`money.AJIO_OTHER_MONEY`, 29 Dec 2026).
* AJIO: ledger lines of type ZK whose text starts with "OrderCancel Chg" or "Minimum ASP". Marketing (TOT) and balance
  transfers are not penalties.
* Flipkart: the Fines sheet, and the product cancellation fee of the orders.
* Flipkart's fines not settled yet are shown only when Seller Hub's list agrees with the payment reports: every fine of the last
  88 days that was settled (taken or given back) has to be in it with the same amount. Else the run says so and shows none. They stand on their own day;
  the month's payment report takes their place.
* Flipkart's "... is generated" notifications (a report we asked for is ready) are left out.
* A portal's announcements are not called new at its first reading.
* Myntra: non-order deductions other than SPF and FM reimbursements. `SplitNOD...` lines carry no reason: they are
  "Unexplained deduction", listed apart and outside the penalty totals.
* Flipkart writes the word "null" where it gives no tier: left out (29 Dec 2026).
* A tier, or a figure, is compared with its value a week before (or the oldest there is until then). A style is listed when its
  rating is down 0.2 or more in about a month and it has at least 10 ratings.
* A source that fails is named, its old rows stay, and the run ends as failed. A month not read is a dash, never 0; one read
  only in part has a star with the reason.

**Result**: `AGENT WORK/PENALTIES AND NOTICES/PENALTIES AND NOTICES.xlsx` (sheets PENALTIES, NOTICES, STANDING, STYLE RATINGS,
COVERAGE). It is also the bot's memory: do not rename its sheets or columns. The first run reads 6 months. Telegram tells what is new
once; the first run calls nothing new.

**On the dashboard**: Money > Penalties and each portal's own Penalties (key `notices`), and a tier that fell, styles that lost stars and new announcements under
Worth a look on Today.

**First live run** (25 Dec 2026): every call answered, the Flipkart tier, Myntra announcements, tier overview and scorecard too. Two
faults, fixed the same day: a Myntra month without non-order lines has no NOD_Comment column (FMCC, Sep 2026) and stopped that
account's later months; and the style ratings were asked sorted by styleId, which Myntra refuses, with minutes of retries. One
month's file that fails is now named and the other months are still read.

**AJIO and Flipkart notices** (25 Dec 2026): the calls come from the endpoint maps the owner gave and the portals' own page scripts.
Only the reading calls are used; the ones that mark a notification as read or edit a story are never called.

AJIO's announcement page was empty for our categories that day; the call itself works.

**Open**: Meesho has notices and penalties too, but eDots has no Meesho login (it is reached only through OMSGuru).
