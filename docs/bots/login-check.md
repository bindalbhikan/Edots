# Login check — `python run.py login-check`

**When**: 8 AM IST daily (`login-check.yml`, started by the worker's cron, `SCHEDULE` in `worker/src/worker.js`),
before the day's runs need the logins. By hand: `/logins` or All channels > 🔐 Login check in Telegram, or run the
workflow (input `only`: some logins, e.g. `myntra,myntra ads`, or one account, `myntra dbcc`). After someone signed in with
**Connect** on the dashboard it runs for that login at once (`docs/apps/portal-logins.md`).

**Result**: a Telegram message only when a login needs the owner, and the state of every login for the dashboard (D1
`portal_login`, Settings > Connections; nothing is written on any portal or on Drive). Built on 14 Dec 2026 (owner):
the Myntra Ads report failed on 13 and 14 Dec because its login had ended, and it was seen only later.

* Every check is read-only: one sign-in or one question per portal, nothing changed on any portal.
  * **Myntra partner portal**, every account of `portals/myntra.py` `ACCOUNTS` (MAIN, DBCC, FMCC, EXIM): the session
    saved on the worker still answers (`check()`), opens the right seller, and does not run out within
    `MYNTRA_SESSION_WARN_DAYS` (3) days (`expiry_warning`, as the sale report's warning).
  * **Myntra Ads**: the saved ads login opens (`myntra_ads.connect()`, which renews it and saves it back, as every
    ads run does).
  * **Myntra Seller API**: the token OMSGuru holds for each account's Myntra channel has not run out
    (`myntra_api.borrowed_token`; OMSGuru renews it itself about monthly, so only an ended one is told).
  * **OMSGuru, AJIO, AJIO SRM, Flipkart Seller Hub, ERP**: the bot can sign in (`workings/core/clients.py`).
  * **Slikk**: its saved token; an ended one is only noted (ℹ️), the next sale run signs in again by SMS code itself.
* What each problem means and what to do comes from `workings/core/failures.py`, the same table the failure alerts
  and the run watcher use. ❌ = the login ended or was refused (the owner signs in again / fixes the password);
  ⚠️ = it runs out within the warning days; ❔ = it could not be checked (portal down, a setting missing): named, so a
  check that could not run is never read as fine.
* All logins work: nothing is sent. The run does not fail for a login that ended: the message is its result.
