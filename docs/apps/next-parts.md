# Next parts

Decided on 23 Dec 2026 from the owner's requests, **not built yet**. A section goes away once its part is live and its own page
(`dashboard.md`, `edots-app.md`, `portal-logins.md`) tells how it works. Build in this order. Each part ends with its tests, its
docs in the same commit, a deploy and a look at the page.

Already live: the redesign, one entry per phone, every portal login's true state and Connect (`portal-logins.md`), GitHub's keys
(`dashboard.md`).

Done on 24 Dec 2026: the phone app (`edots-app.md`), the list of reports and the real run statistics (Workings). Left out on purpose:
the old app's screens for eDots tasks, helpers and the model per kind of work (the Rust agent behind them is gone), and its
other connectors (Google, GitHub ...: none was ever connected and nothing uses them; `docs/edots/connectors.md`).

## Looked at on the live page

Every page was looked at with real numbers by 24 Dec 2026 in light (Today in dark too), and measured with the sample data at 390 and 1707 px.
Only the VMS table of two days slides sideways on a phone, on purpose. Not looked at: the side sheets with a real request in them.

## Trying things out

`scripts/dashboard/` (its README): pictures of every page with sample data, and Connect with the real add-on in a real browser
against a made-up portal.
