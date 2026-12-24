# Next parts

Decided on 23 Dec 2026 from the owner's requests, **not built yet**. A section goes away once its part is live and its own page
(`dashboard.md`, `edots-app.md`, `portal-logins.md`) tells how it works. Build in this order. Each part ends with its tests, its
docs in the same commit, a deploy and a look at the page.

Already live: the redesign, one entry per phone, every portal login's true state and Connect (`portal-logins.md`), GitHub's keys
(`dashboard.md`).

Done on 24 Dec 2026: the phone app (`edots-app.md`), the list of reports and the real run statistics (Workings). Left out on purpose:
the old app's screens for eDots tasks, helpers and the model per kind of work (the Rust agent behind them is gone), and its
other connectors (Google, GitHub ...: none was ever connected and nothing uses them; `docs/edots/connectors.md`).

## Still to look at on the live page

The redesign was looked at with real numbers on Today, Sale, VMS, AJIO TAT, Phones and Connections. Not yet: AJIO SPF, Myntra SPF,
Returns, Ads, Workings, Schedule, Changes, the other parts of Settings, the side sheets, dark, and a 1707 px wide screen.

## Trying things out

`scripts/dashboard/` (its README): pictures of every page with sample data, and Connect with the real add-on in a real browser
against a made-up portal.
