# Portal clients in Rust: the wire, the live switch and the dry run

Python stays production for every login, report download, upload and post. The Rust ports of the same clients sit
next to it, ready, behind one switch.

## The live switch: `ULTRON_RUST_LIVE`

Every Rust portal client sends through `ultron_core::wire`. Its `Live` wire refuses to send anything unless
`ULTRON_RUST_LIVE=1`: with the switch off (the default, in CI and in every run until the owner turns it on) a send
fails with "not sent: Rust network calls are off" before anything leaves the machine.

Why off: a Rust login to a portal can end a Python bot's session there, and an upload, a ticket, a comment or a post
cannot be undone, so it cannot be "shadowed" the way a working's numbers are. The owner turns it on per run when a
client is to take over from Python.

## The dry run: `fixtures/golden/wire/<client>.json`

`rust/tools/golden_wire.py` runs the Python client with httpx's transport replaced: each hop of each request
(method, URL with its query, headers with the cookies sent, body) is written down and answered from made-up
answers. `crates/ultron-portals/tests/wire_parity.rs` runs the Rust client on a `Replay` of those answers: every
request it builds must equal Python's, it may not add or miss a call, and each step must return what Python
returned. Headers httpx adds by itself (host, content-length, accept-encoding, connection, its own user agent) and a
multipart boundary are not compared.

So a dry run proves the Rust client would send byte-for-byte what Python sends, for logins, downloads and the calls
that change something (tickets, comments, attachments), without sending any of them.

| Client | Rust | Dry run covers |
|---|---|---|
| AJIO Seller Central | `ultron_portals::ajio` | login (Reliance form, redirects by hand, cookies), RTV / credit note / order reports (a 502 retried, "No records found"), listings, inventory export (an export reused, one asked for, polling), tickets (list, details, comment with a lost answer, attachment), return orders, SPF and general tickets (a lost answer found on the portal), the ticket bodies |
| DigiBizz ERP | `ultron_portals::erp` | login (the web app's AES password, the token refresh, its headers), a report's columns read from its SQL, the whole report sorted in one read (a count that disagrees asked again), a server-side filter, a report that lost fields |
| Reliance SRM | `ultron_portals::srm` | the SAP BSP login (escaped XSRF value, the form as SAP wants it), the hand-over to srm-rrscm (a POST redirected to a GET), the token, the ledger lines and the PAYMENT layout |
| Slikk dashboard | `ultron_portals::slikk` | the token kept on the worker (read and saved as Python writes it), the token's end, the SMS code read from the Phone OTP sheet's rows, a refused token (new login: code sent, sheet polled, code verified, token saved), an expired token, the company from the profile, the sales window (a 502 retried), units by order date. The Phone OTP sheet itself is read through the Sheets API (`slikk::sheet_rows`) with no dry run: Python reads it with gspread |
| OMSGuru return lookups | `ultron_portals::omsguru::returns` | the order page read (forward AWB and carrier from the tracker, the latest status, each item's return status and Return Log line, the login page as an error), the AJIO lookup (search order, SKU with a brand prefix, the received row, the forward AWB when no item matches, a failed search), many lookups on workers in input order, Myntra SPF's statuses with the failed keys and the note. Tested on made-up pages (the real client's requests are the ones `omsguru_parity` already checks) |
| Myntra Seller API | `ultron_portals::myntra_api` | open order lines in 7-day windows across statuses and pages (an order read once), the order details on workers (a 500 tried again, a failing order stopping the read or left out), the fields kept (no customer data, times read), an API refusal and a 400 with its message, the token borrowed from the OMSGuru channel page (JSON or plain, expired, missing). Python calls it through urllib: the golden records those calls too |
| Myntra Ads | `ultron_portals::myntra_ads` | the pasted login read (JSON, DevTools lines, Cookie header, cURL; only the ads cookies), the boot call renewing the cookies and the ad accounts read from the teams, the renewed login saved back on the worker, account details, the summary, report views page by page (a 502 asked once more), a 404 and a refused status as Python words them, a login that ended |
| Flipkart Seller Hub | `ultron_portals::flipkart` | the JSON login (a refused login worded as Python, cookies, the CSRF token), Earn More and FBF units page by page, the report centre (the list group by group with a group that fails left out and a request listed twice, a request reused, one asked for after an old one, a failed request asked again, the daily quota, a report not ready, a list in another shape, the download), listings read again and in parts by category and brand (the filter tree in its own order, a count missing, a state over the limit), stock, the tier, the settlement calculator, the rate card (a 502 tried again), price history, the price update (only with the live switch on) and the seller name |
| OMSGuru stock by rack | `ultron_portals::omsguru::stock` | Python `stock_update/oms.py` on its own OMSGuru session: the login (refused as Python words it), the rack list page by page (a 500 tried again, columns changed, rows short, a lost session), the import CSV, an import still running or a file already held (nothing sent), the upload with the form's hidden fields, the page's own call with its CSRF token, the import, its result read from the notifications and its error file, the putaways, a putaway's lines, assign and complete, and a page that is not there (tried 3 times) |
| Small outward calls | `ultron_portals::services` | the dashboard push (with `published_at`; a refusal is a false), the phone jobs of the ULTRON app's Agent mode (status, online, a job queued and collected, a phone that answers late or not at all, a job gone, the shared time budget), the WhatsApp alert (cut at 1,000 characters, a refused key), the Myntra portal login kept on the worker (read, none, saved, refused), GitHub Actions (workflows, runs, one run with its local start time, a 404 as httpx words it, jobs, a workflow started, failed jobs run again, refusals). |
| Myntra partner portal | `ultron_portals::myntra_portal` | Python `workings/portals/myntra.py` (curl_cffi stood in by httpx in the golden): the saved login read (JSON, Cookie header, cURL, `{"cookie": ...}`; empty and unreadable refused) and its expiry warning, the session check (an authorization error tried again after 10 s, logged out, a login page, the portal down after its tries, an error status, a gateway answer that leaves a claim unsure), the seller id, OTC, payouts page by page (a payout in another shape named), invoices and their PDFs, payment advices and their breakup, report jobs (the whole history page by page, the cool-down wait, a snapshot report, a job reused or asked again, a queued job collected, a failed one asked again, which days a report holds in full from its data stamp, nothing asked for when the 9 AM batch has no report), style ratings, the style list (gzip), SPF tickets, claims, comments, replies, disputes, the SJIT item, a bulk claim file uploaded and filed (1 to 500 lines), colour grouping submit, jobs and report, and the cookies kept. Live use needs Chrome TLS (Akamai refuses plain clients), which this wire does not do yet |
| GitHub run output | `ultron_portals::services::GitHub::output`, `ultron_portals::artifact` | Python `github.output` and `crypto.decrypt`: the run's artifacts listed, each archive downloaded once (the redirect to the blob followed without the token), the encrypted member found in the zip (an artifact without one left out), `openssl enc -aes-256-cbc -pbkdf2 -iter 200000` undone, the tar.gz unpacked (pax long names; names leaving the folder dropped), the `output/` folder kept, one folder or one per artifact (a name that is not plain becomes `artifact-N`), a finished run kept whole (`<id>.done`), a run still going asked again, no artifacts, a wrong key (`Invalid padding bytes.`) and no ARTIFACT_KEY |
| Myntra pricing | `ultron_portals::myntra_pricing` | Python `workings/portals/myntra_pricing.py` on the partner portal's session (read only): recommendations page by page (another seller's refused), the contract and its commission model (none, no model), rate card terms in batches (704 = no term, any other refusal, an answer of another length), the style's level (an unknown style is none), the settlement calculator (an answer without the fulfilment's breakdown asked again, then refused), the GT fee slabs found to the rupee, the logistics rate card PDF in force (and none in force), a logout, a portal down then up (waits 3, 6 s) and a page in place of data (5 tries). Python asks in 4 threads, Rust one call after another. Live use needs Chrome TLS, as the partner portal |

## The clients that already were in Rust

Behind the same switch now, for every step that sends something out: OMSGuru's Push Inventory and export requests
(`ultron_portals::omsguru`), Drive uploads and new folders (`ultron_core::drive`), Telegram messages and files
(`ultron_core::telegram`). Their reads stay as they were. The OMSGuru login and search that the AJIO TAT shadow can
use stay behind their own switch (the repo variable AJIO_TAT_SHADOW_LIVE, off).
