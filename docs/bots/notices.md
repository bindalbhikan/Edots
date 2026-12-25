# Penalties and notices — `python run.py notices`

**When**: 11:00 AM IST daily (`notices.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). By hand:
`/notices` on Telegram, Run on the dashboard, or `--today YYYY-MM-DD`, `--no-upload`, `--no-telegram` on a PC.

**What it is for** (owner, 24 Dec 2026): portal warnings, penalties and rating drops in one place. Read only: it changes
nothing on a portal and raises no claim.

| | AJIO | Flipkart | Myntra (each active account) |
|---|---|---|---|
| Penalties | SRM ledger, up to today | saved monthly payment report, up to the end of last month | saved monthly payment reports; this month from its payouts so far |
| Announcements | not read: no call known, needs a browser capture | not read: only a count call is known | yes |
| Tier and rating | not read | seller tier and what it is made of | orders fulfilled, returns, cancellations; quarterly stars if the portal gives them; star rating per style |

**Rules** (`money.py`, `standing.py`)

* An amount is positive when the portal took it, negative when it gave it back. The two are shown apart, never netted.
* AJIO: ledger lines of type ZK whose text starts with "OrderCancel Chg" or "Minimum ASP". Marketing (TOT) and balance
  transfers are not penalties.
* Flipkart: the Fines sheet, and the product cancellation fee of the orders.
* Myntra: non-order deductions other than SPF and FM reimbursements. `SplitNOD...` lines carry no reason: they are
  "Unexplained deduction", listed apart and outside the penalty totals.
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

**Open**: AJIO notices and ratings need a capture.
