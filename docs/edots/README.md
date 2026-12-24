# eDots: the app's side

- [app-api.md](app-api.md): the routes the eDots app calls
- [connectors.md](connectors.md): the portal logins (Connect on the dashboard) and the connector routes

The agent that answers on Telegram, in the app and on the dashboard is the Python one: `src/edots/agents/`,
`docs/ARCHITECTURE.md`.

**No Rust** (owner, 24 Dec 2026: "remove 100% rust"): the Rust port of the workings (`rust/`, never in production use since
21 Dec) and the Rust multi-agent harness (`edots/`, which only watched and never answered since 21 Dec) are out of the
project. With them went the approved connector calls (sending a mail, creating an event ... through a connected app): no app was
ever connected and no call was ever made. The last state with both is commit `0b2b3e0`.
