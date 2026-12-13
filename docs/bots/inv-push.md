# OMSGuru inventory push — `python run.py inv-push`

**When**: failed listing retries daily at 10:15 AM and 3 PM IST. Full channel pushes run every 3 hours, 12 / 3 / 6 / 9 AM and PM IST (`inv-push.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`). On demand: run the workflow by hand
(`dry_run` = 1 only lists the channels).

* Channel > List Channels in OMSGuru: every channel with **Inventory Sync Enabled = Yes** gets
  Related Actions > **Push Inventory** (all its listings), one after the other. 20 Oct 2026: 12
  channels (COCOBLU, Nykaa Fashion, Ajio Api, Myntra x4, Snapdeal, Amazon x2, Meesho, Flipkart).
* OMSGuru answers HTTP 500 for a few minutes at times (login page, 15 Nov 2026): every OMSGuru GET
  (`ultron.portals.omsguru`) tries a server error or a dropped connection up to 7 times over about
  3 minutes, any other refusal 3 times.
* `INV_PUSH_SKIP` (repo variable): channel ids never pushed, comma separated.
* Telegram after every run: one message, each channel ✅ pushed or ❌ failed (a failed channel
  does not stop the others). Not sent on a dry run.
* The result is the message OMSGuru shows after the push ("Inventory will be pushed out shortly").
  OMSGuru's site-wide notices (`div.alert` on every page) are skipped: a message already on the
  channel page before the push is not its result (a Flipkart API notice failed every channel, 9-10 Dec 2026).
  The failed listing retry looks for "marked to retry inventory push successfully" in every message.
  When OMSGuru drops a later page (404) and page 1 holds only rows this run already retried (they failed
  again), the retry is done if there is one page left, else walks the pages again once per progress made.
* GitHub turns off scheduled workflows of a repo with no commits for 60 days; it says so by email.

Use `python run.py inv-push --retry-failed` or the inv-retry workflow to retry the Failed queue in each warehouse. The worker starts it at 10:15 AM (after the 10 AM stock update) and 3 PM IST daily. A dry run counts listings. Telegram: 📋 Menu > 📦 All channels > ❌ Failed listings (🧪 Count failed = dry run,
⚠️ Push again now asks first), or `/invretry` / `/invretry dry`. If a stale next-page link disappears during processing, the run reads the first page again to confirm the queue cleared.
