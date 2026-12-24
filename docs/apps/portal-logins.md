# Portal logins: seen, and made new from the dashboard

The owner, 23 Dec 2026: "a login that failed should connect as soon as I click Connect", "the portal's address opens
directly, I enter ID and password, and the session is there by itself", and, about a browser on GitHub, "Myntra is
blocking; do it directly from the dashboard". So the person signs in **in their own browser**, on the portal's own page, and
eDots takes over the login that comes out. eDots never sees the password, never answers a CAPTCHA and never signs out of a
portal.

## What the person sees

**Settings > Connections** lists every portal login as the login check found it (`docs/bots/login-check.md`, 8 AM): Connected,
Runs out soon, Signed out, Could not be checked, Signs in by itself. What needs someone stands first. Every line has
**Connect** (or Connect again: a login can be made new before it breaks). **Today** names a login that ended together with
the workings that stopped because of it, with the same button; after the sign-in those workings get **Run again**.

| The login | What Connect does |
|---|---|
| Myntra partner portal (one per account), Myntra Ads | the portal's sign-in page opens in a private window; the person signs in; the window closes by itself; the new login is saved and tried (about a minute) |
| OMSGuru, AJIO, AJIO SRM, Flipkart, ERP | eDots signs in by itself with the saved ID and password, so it only tries again and says what the portal answered; a changed ID or password is saved from the same sheet (`dashboard.md`, GitHub's keys) |
| Myntra Seller API (OMSGuru's token), Slikk (SMS code) | says where the login comes from, and Check again |

"Connected" is only ever said after the login check has really used the login.

## The add-on (once per computer)

No web page may read another site's login, so the window needs a small add-on for Chrome or Edge, **eDots Connect**
(`dashboard/web/public/connect/`). Connect shows the steps when it is missing: download `/connect.zip`, unpack it, open
`chrome://extensions`, Developer mode on (**and left on**: Chrome switches such an add-on off without it), Load unpacked,
then Details > **Allow in Incognito**. The private window keeps eDots' login apart from the person's own: neither ends the other.

- It can reach only `*.myntrainfo.com` and `*.myntra.com` (written `*://`, never `https://`: Myntra's login cookies carry no
  `Secure` mark, and Chrome hides such a cookie from an add-on that may only read https; version 1.0 waited for ever at the
  first real sign-in because of it, 23 Dec 2026), and only the dashboard's own address may talk to it
  (`externally_connectable`; `/connect.zip` puts the address it was downloaded from into `manifest.json`).
- It does nothing until Connect is pressed: it opens the sign-in page, waits until the login cookies are there, asks the portal
  who signed in, hands both to the page, clears them from the private window and closes it. It never logs out. If the portal
  says that someone is in but their login cannot be seen, it says so instead of waiting on.
- **Every change to it gets a higher `version`** in `manifest.json`. When an older one cannot do the job any more, raise `NEEDS`
  in `web/lib/connect.ts` too: the page then shows how to replace it before any window opens. Chrome does not update such an
  add-on by itself; its switches stay on when it is replaced.
- After a change run `scripts/dashboard/try_connect.py` (its README): the real add-on in a real browser, against a made-up
  portal that sets its cookies as Myntra does.
- Its icons and the dashboard's own are the eDots mark of `favicon.svg`, drawn by `python scripts/dashboard/icons.py` (version 1.2,
  24 Dec 2026: before that they were Flutter's logo).
- Its id comes from the `key` in its manifest (`ADDON` in `web/lib/connect.ts`; a test compares them).
- A phone's browser takes no add-on. In the eDots app, Connect opens the portal in the app itself (`PortalActivity.kt`), with the
  same facts and the same way on, `from: 'phone'`.
- Another portal that needs a person: its facts in `worker/logins.js` (`window`), its hosts in `manifest.json`.

## How a login travels

```
 Connect -> add-on: private window with the portal's page -> the person signs in -> cookies + "who is this" (the portal's answer)
   -> POST /api/edots/connectors/<id>/session   dashboard -> app API (edots.manage or agent.manage, 100 KB, audit without the cookies)
   -> worker/logins.js signedIn                 right names, right address, whose account -> KV as the workings read it
   -> login-check.yml for that login            -> PUT /api/edots/connectors/portal-status -> D1 portal_login -> the page
```

- The login is saved for the account it **really** is: the portal's seller number is compared with the one the login check
  reported. Signed in as another account of the seller: that one is made new and the page says so. Unknown number: refused,
  nothing is saved.
- A bot that was running with the old login cannot save it over the new one (`olderLogin`: the one whose `session` cookie
  ends first is the older).
- No route gives a cookie back. They live only in the worker's KV (`myntra_session`, `myntra_session_<account>`,
  `myntra_ads_session`).
- A Telegram note says who made which login new.

## Where the states come from

D1 `portal_login` (migration `0022`): one row per login: state, what was seen, what to do, the seller number, when it was
looked at (`checked`) and when a person last signed in (`connected`, `connected_by`). Only the login check writes the state.
A look at one login (Connect, Check again) also looks at every other login someone signed in to since, because GitHub keeps
only the newest waiting run. `GET /api/edots/connectors` gives them as `logins`, with how each is made new (`window` or the
names of its `secrets`); the live overview (`/api/workspace`, `connections`) gives the state only.

Which failed run belongs to which login is read from the reason written down for the run (`stoppedBy` in
`web/lib/connect.ts`, tested against the sentences of `workings/core/failures.py`): a new sentence there needs a line in
`dashboard/test/logic.test.ts`.

## By hand, if the dashboard is down

`python scripts/myntra/myntra_session.py <ACCOUNT>` (`scripts/myntra/README.md`) still saves a login from a copied cookie header.
