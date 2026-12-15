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
