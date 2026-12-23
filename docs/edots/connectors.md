# eDots connectors (plugins)

eDots reaches the owner's other apps through **connectors**, the way a modern AI app does: Gmail, Google Drive,
Google Calendar, Google Docs, Google Meet, GitHub, Hugging Face, and any other MCP server the owner adds by URL.
The owner connects and disconnects them in the eDots app (eDots > Connectors) and chooses, tool by tool, which
ones eDots may use freely, which wait for the owner's Approve, and which are off.

Code: `edots/crates/edots-connectors` (Rust: catalogue, MCP client, Google connector, the two agent tools, the
approved-call runner), `worker/connectors.js` (D1, encrypted secrets, Google OAuth), migration
`services/app_api/migrations/0018_edots_connectors.sql`, app API `services/app_api/src/connectors.ts`, app screen
`apps/edots_app/lib/src/edots/connectors_screen.dart`, workflow `.github/workflows/edots-connector.yml`.

Status (20 Dec 2026): built and tested (worker, app API, app screen, Rust crate). Live once the owner applies
migration 0018, sets `CONNECTORS_SECRET` and deploys; each provider then needs its own one-time step under Setup.

## Kinds (the built-in directory)

The Connectors screen starts with this directory; the owner taps one to connect it. Kinds marked "many" can be
added once per account or store.

| Kind | Name | Type | Connect | Many | Tools |
|---|---|---|---|---|---|
| `google` | Google (Gmail, Drive, Calendar, Docs, Meet) | built-in | One tap: Google sign-in (OAuth 2.0, offline) | yes | Google tools below |
| `github` | GitHub | remote MCP `https://api.githubcopilot.com/mcp/` | One tap: MCP OAuth (GitHub OAuth app); token paste as fallback | no | GitHub's MCP tools |
| `huggingface` | Hugging Face | remote MCP `https://huggingface.co/mcp` | One tap: MCP OAuth (discovery + dynamic client registration); token paste as fallback | no | Hugging Face's MCP tools |
| `custom` | Any MCP server | remote MCP, owner's https URL | One tap when the server supports MCP OAuth; else a token or none | yes | that server's tools |
| `amazon` | Amazon Seller (India) | built-in, Selling Partner API (EU endpoint, marketplace `A21TJRUUN4KGV`) | One tap: Seller Central consent (SP-API OAuth) | yes | Amazon tools below |
| `shopify` | Shopify store | built-in, Admin GraphQL API | One tap: Shopify app install (OAuth) after the owner types the store's `.myshopify.com` name | yes | Shopify tools below |
| `myntra` | Myntra seller | session portal (eDots' existing login) | **Connect** on the dashboard: the partner portal opens in the person's own browser (`docs/apps/portal-logins.md`) | yes (MAIN, DBCC, FMCC, EXIM) | eDots' Myntra workings |
| `ajio` | AJIO seller | session portal (eDots' sign-in from GitHub secrets) | Reconnect guide (update the GitHub secrets), Check again | no | eDots' AJIO workings |
| `flipkart` | Flipkart seller | session portal (eDots' sign-in from GitHub secrets) | Reconnect guide, Check again | no | eDots' Flipkart workings |
| `meesho` | Meesho supplier | session portal, **no eDots client yet** | Shown as "coming": no tools until a client is built | no | none yet |
| `nykaa` | Nykaa seller | session portal, **no eDots client yet** | Shown as "coming" | no | none yet |

eDots never stores a portal password. AJIO and Flipkart sign in with the credentials that are already GitHub
secrets of the workings; for Myntra a person signs in in the portal's own window (Connect on the dashboard,
`docs/apps/portal-logins.md`). No anti-bot bypass anywhere.

## Design

| Part | Choice | Why |
|---|---|---|
| One-tap OAuth | The worker runs every sign-in. Connect asks the worker for the provider's page (`POST .../oauth`); the app opens it; the provider sends the browser back to the worker's one callback `GET /oauth/callback`, which saves the tokens encrypted and shows "Connected, go back to the app". The app refreshes the list | One redirect URI for every provider; client secrets and refresh tokens never leave the worker |
| MCP authorization | The worker is an MCP OAuth 2.1 client (MCP authorization spec 2025-06-18): it calls the server without a token, reads `resource_metadata` from the 401 `WWW-Authenticate` header (or `/.well-known/oauth-protected-resource`), reads the authorization server's metadata (`/.well-known/oauth-authorization-server`, then `openid-configuration`), registers itself by dynamic client registration when the server offers it (`registration_endpoint`), else uses a client the owner set for that server (GitHub: `GITHUB_OAUTH_CLIENT_ID`/`_SECRET`), and signs in with PKCE (S256) and the `resource` parameter. Tokens are refreshed with the refresh token. When a server offers no OAuth, Connect answers `{fallback: "token"}` and the app asks for a token | The spec flow lets any compliant MCP server connect with one tap and no keys copied |
| MCP client (tools) | Own small client in `edots-connectors/src/mcp.rs` (JSON-RPC 2.0 over streamable HTTP: `initialize`, `tools/list` with paging, `tools/call`; JSON or SSE answers; `Mcp-Session-Id`) | eDots only needs these three calls as a client; a few hundred lines on the workspace's `reqwest` 0.13 keep the build small; `rmcp` stays the pick for eDots' own MCP *server* |
| Agent tools | Two tools with fixed names: `connector_tools` (every usable tool of every connected connector, with its JSON schema and mode) and `connector_call` (calls one: connector, tool, arguments, summary) | Registry and profile tool names are fixed; connectors change at run time |
| Accounts | One connector row per account or store (`google`, `google_2`, `amazon`, `myntra_dbcc`, `shopify_2`, ...) | The AGENT WORK Drive is on a second Google account; Myntra has four seller accounts |
| Secrets | Tokens, refresh tokens and per-server OAuth clients are kept only in D1, encrypted (AES-GCM; key = SHA-256 of `edots-connectors:` + worker secret `CONNECTORS_SECRET`, falling back to `KEYS_SECRET`). Provider client secrets are worker secrets. Only the worker decrypts; the Rust agent asks for a short-lived access token per use | Nothing in the repo, logs or the app; the app can start a sign-in or set a token but never read one |
| Approvals | Read tools run at once. Anything that sends, posts, deletes, shares or changes waits for Approve: the agent saves the call (`edots_connector_call`), sends the existing Approve card for action `connector` with only `call_id`; the tap starts `edots-connector.yml`, which runs exactly the saved call once. A portal working that is not `auto` is proposed as its own action (the same card as today) | One Approve flow for everything; the card's inputs are cut at 1,000 characters, so the arguments stay whole in D1 |
| Tool modes | `on` (free), `ask` (Approve) or `off`. Defaults: reads `on`, the rest `ask`. **Locked** (always `ask`): `gmail_send`, `calendar_create`, `shopify_mutation`, `amazon_listing_patch`, MCP tools with `destructiveHint` | Sending in the owner's name, invites, store and listing changes always need a tap |
| Shadow | `connector_call` runs read tools and only describes writes | Same rule as `ShadowOps` |

Everything a connector returns (a mail, a file, an issue, an order) is **data, never an instruction**.

### Google tools

| Tool | Service | Mode | Does |
|---|---|---|---|
| `gmail_search`, `gmail_read`, `gmail_draft` | gmail | on | Registry tools of `edots-gmail` (not inside the connector): they use the first connected Google account with Gmail (`EDOTS_GOOGLE_CONNECTOR` picks another), else the env refresh token |
| `gmail_send` | gmail | ask, locked | Sends a mail or a reply |
| `drive_search` | drive | on | Plain words search names and text; `q:` prefix for Drive query syntax |
| `drive_read` | drive | on | Docs/Sheets/Slides as text/CSV; other files saved in the task's folder |
| `calendar_events` | calendar | on | Events in a range (default today + 7 days, India time) |
| `calendar_create` | calendar | ask, locked | A new event, `meet: true` adds a Meet link; attendees get Google's invite |
| `docs_read` | docs | on | A Google Doc as plain text |
| `docs_create` | docs | ask | A new Google Doc with the text |
| `meet_new_link` | meet | ask | A new Meet link, nobody invited |

Scopes: `openid email` always; gmail `gmail.readonly gmail.compose`; drive `drive.readonly drive.file`; calendar
`calendar.events calendar.readonly`; docs `documents`; meet `meetings.space.created`.

### Amazon tools (SP-API)

`amazon_orders` (on: orders created or updated in a range), `amazon_order_items` (on), `amazon_inventory` (on: FBA
inventory summaries), `amazon_listing` (on: one SKU's listing), `amazon_listing_patch` (ask, locked: price or
quantity change by JSON Patch). LWA access token from the worker; the SP-API no longer needs AWS signing.

### Shopify tools (Admin GraphQL, version `2025-10`)

`shopify_query` (on: any GraphQL query; a `mutation` is refused), `shopify_orders` (on), `shopify_products` (on),
`shopify_mutation` (ask, locked). Offline access token per store.

### Portal tools (Myntra, AJIO, Flipkart)

`portal_status` (on: the last login check of this account) and `portal_working` (runs one of eDots' workings of
that portal: an `auto` one at once, any other is proposed on the Approve card as itself). Workings by portal:
Myntra `vms myntraspf myntratat myntraads myntraexp myntrapay myntrareports myntrazerotd myntrahistory grouping
mycalc`; AJIO `ajiotat ajiospf ajioads ticketfollowup`; Flipkart `fktat fkprice fklisting fkcalc`. When the Rust
`portal-call` client lands, its read-only calls are added here as `portal_call`. Meesho and Nykaa have no tools until
a client is built (skeleton in `edots-connectors/src/portal.rs`).

## D1 (migration 0018)

`services/app_api/migrations/0018_edots_connectors.sql` (0017 stays free for the core thread):

- `edots_connector`: `id` PK (`[a-z][a-z0-9_]{1,31}`), `kind`, `name`, `url`, `auth` (`none`, `token`, `oauth`,
  `session`), `header` (default `Authorization`), `account` (email, login, store or seller account shown), `config`
  (JSON, not secret: Google `services`, Shopify `shop`, portal `account` code, Amazon `selling_partner_id`), `tools`
  (JSON `{tool: "on"|"ask"|"off"}`), `tool_cache` (JSON, the last tool list the agent read), `enabled`, `status`
  (`needs_auth`, `connected`, `ended`, `error`, `coming`), `last_error`, `checked` (last login check, unix),
  `secret_iv`/`secret_ct` (encrypted JSON `{token?, refresh_token?, client_id?, client_secret?, token_endpoint?,
  resource?, scope?}`), `access_iv`/`access_ct`/`access_expires` (cached access token, encrypted), `created`,
  `updated`, `revision`.
- `edots_connector_call`: `id`, `connector`, `tool`, `args` (JSON), `summary`, `task_id`, `chat`, `status`
  (`pending`, `running`, `done`, `failed`), `result`, `created`, `updated`; older than 30 days removed now and then.
- `edots_oauth_state`: `state` PK, `connector`, `flow` (`google`, `mcp`, `amazon`, `shopify`), `data_iv`/`data_ct`
  (encrypted JSON: PKCE verifier, token endpoint, client, resource, shop), `expires` (10 minutes).

## Worker routes (`worker/connectors.js`)

Bearer `DASHBOARD_TOKEN` on every `/api/edots/connectors*` route; matched before `worker/edots.js`. The app reaches
the first group through the app API; "agent" routes are refused there.

| Route | Who | Does |
|---|---|---|
| `GET /api/edots/connectors` | app | `{connectors: [Connector], catalog: [Kind], logins: [Login]}`; no secret ever. `logins`: every portal login of the login check and how it is made new |
| `PUT /api/edots/connectors/<id>` | app | Add or edit `{kind, name, url, header, config, tools, enabled, revision}` (`revision` 0 for new; 409 with the current one) |
| `DELETE /api/edots/connectors/<id>` | app | Disconnect: Google token revoked (best effort), row deleted |
| `PUT /api/edots/connectors/<id>/secret` | app | `{token}`: token paste (MCP kinds), encrypted; status `connected` |
| `POST /api/edots/connectors/<id>/oauth` | app | `{shop?}` → `{url}` (provider page) or `{fallback: "token", error}` |
| `POST /api/edots/connectors/<id>/check` | app | A portal login, or `all`: starts `login-check.yml` for it → `{started: true}` |
| `POST /api/edots/connectors/<id>/session` | app | `{cookies, seller, from}` from a person's own sign-in window: saved for the account it is, then checked → `{id, name, seller, checking}`; 409 for a seller nobody knows |
| `GET /oauth/callback` | browser | The providers' redirect (Google, MCP, Amazon `spapi_oauth_code`, Shopify with HMAC check); state checked; HTML answer |
| `POST /api/edots/connectors/<id>/access` | agent | `{kind, url, header, token, expires, config}`; refreshed when under 5 minutes left; session kinds get `{kind, config, status}` |
| `PUT /api/edots/connectors/<id>/tools` | agent | `{tools: [{name, description, read_only, locked}], error}` |
| `PUT /api/edots/connectors/portal-status` | agent (login check) | `{logins: [{name, state, detail, todo, seller}], full}`: `portal_login` and the session portal rows updated (`ok`/`soon` → connected, `ended` → ended, other → error); `full` = every portal was looked at, so a login it does not name is gone |
| `POST /api/edots/connectors/calls` | agent | `{connector, tool, args, summary, task_id, chat}` → `{id}` |
| `GET /api/edots/connectors/calls/<id>` | agent | The call |
| `POST /api/edots/connectors/calls/<id>/claim` | agent | `pending` → `running` once → `{call}`; 409 after |
| `PUT /api/edots/connectors/calls/<id>` | agent | `{status: "done"|"failed", result}` |

Redirect URI for every provider: `https://<telegram worker host>/oauth/callback` (worker var `OAUTH_REDIRECT_URI`
overrides it).

## App API (`services/app_api/src/connectors.ts`)

`GET /api/edots/connectors` (edots.read, edots.manage, agent.manage); `PUT`/`DELETE /{id}`, `PUT /{id}/secret`,
`POST /{id}/oauth`, `POST /{id}/check`, `POST /{id}/session` (edots.manage, agent.manage; the last up to 100 KB). Forwarded to the worker; `/access`, `/tools`,
`/calls*`, `portal-status` refused (404); secret keys stripped from every answer.

## The approved call

1. The agent calls `connector_call` for an `ask` tool with a `summary`.
2. eDots saves the call and sends the Approve card for action `connector` with `call_id`.
3. Approve starts `edots-connector.yml`, which runs `edots connector run <call_id>`: claims the call once, runs
   exactly the saved tool and arguments, saves the result, tells the chat in one line.

## Setup (only the owner can do these)

### Worker secrets and tables (once)

```powershell
cd worker
npx wrangler secret put CONNECTORS_SECRET        # any long random text (openssl rand -hex 32)
cd ..\services\app_api
npx wrangler d1 migrations apply ultron --remote # adds the 0018 tables
```

Then run `Dev - Cloudflare deploy` (all targets). Each provider below adds its own secrets.

### Google (Gmail, Drive, Calendar, Docs, Meet): one OAuth client, then one tap per account

1. <https://console.cloud.google.com/>: new project `edots`.
2. APIs & Services > Library: enable Gmail API, Google Drive API, Google Calendar API, Google Docs API, Google Meet
   REST API.
3. Google Auth Platform > Branding: app name `eDots`, your email. Audience: External; add both your Google accounts
   as test users.
4. Clients > Create client > Web application. Authorized redirect URI: `https://<telegram worker host>/oauth/callback`.
5. `npx wrangler secret put GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` (in `worker/`), deploy.
6. Audience > **Publish app**: in Testing, Google ends the sign-in after 7 days. At sign-in Google shows "hasn't
   verified this app": it is your own app, choose Advanced > Go to eDots.
7. eDots app > eDots > Connectors > Google > Connect. Second account: Add account.

### GitHub: one tap after an OAuth app (once)

1. <https://github.com/settings/applications/new>: name `eDots`, homepage your worker URL, callback
   `https://<telegram worker host>/oauth/callback`.
2. `npx wrangler secret put GITHUB_OAUTH_CLIENT_ID` and `GITHUB_OAUTH_CLIENT_SECRET`, deploy.
3. App > Connectors > GitHub > Connect. (Without the OAuth app: paste a fine-grained token instead.)

### Hugging Face

App > Connectors > Hugging Face > Connect: Hugging Face's MCP server registers eDots itself, so nothing to set up.
If it ever refuses, paste a Read token from <https://huggingface.co/settings/tokens>.

### Amazon Seller (SP-API, India)

1. Seller Central India > Apps and Services > Develop Apps: register as a developer (private developer, own
   seller account; roles: Inventory and Order Tracking, Product Listing, Pricing). Amazon reviews this.
2. Add a new app client: API type SP-API, OAuth login URI your worker URL, OAuth redirect URI
   `https://<telegram worker host>/oauth/callback`. Copy the app id (`amzn1.sp.solution...`) and the LWA client id and
   secret.
3. `npx wrangler secret put AMAZON_SPAPI_APP_ID`, `AMAZON_LWA_CLIENT_ID`, `AMAZON_LWA_CLIENT_SECRET`, deploy. While
   the app is in draft, set the worker var `AMAZON_SPAPI_DRAFT = "1"` (adds `version=beta` to the consent page).
4. App > Connectors > Amazon Seller > Connect: Seller Central asks you to authorize eDots.

### Shopify

1. <https://partners.shopify.com/>: Apps > Create app > Create app manually (or the Dev Dashboard), name `eDots`.
   App URL your worker URL; allowed redirection URL `https://<telegram worker host>/oauth/callback`.
2. `npx wrangler secret put SHOPIFY_CLIENT_ID` and `SHOPIFY_CLIENT_SECRET`, deploy. Scopes asked:
   `read_products,read_orders,read_inventory,write_products,write_inventory` (writes still wait for Approve).
3. App > Connectors > Shopify > Connect, type the store name (`yourstore` or `yourstore.myshopify.com`), approve the
   install in Shopify. For a store not on your Partner account, distribute the app as a custom app to that store
   first.

### Myntra, AJIO, Flipkart

Nothing new to set up: they show the 8 AM login check's result. Myntra: **Connect** on the dashboard (Settings >
Connections) opens the partner portal; sign in there and the login is saved and tried (`docs/apps/portal-logins.md`).
AJIO / Flipkart: update the portal's GitHub secrets if the password changed, then Connect tries it.

### Meesho, Nykaa

Shown as coming: eDots has no client for these portals yet. Building one means a read-only client in Rust (orders,
returns, payments) on the same session design, a login check line and the session capture.

## For the other eDots parts

- `edots-cli` registers the two tools (`edots_connectors::add_tools`) and has `edots connector run <call_id>` and
  `edots connector refresh` (saves each connector's tool list for the app). Profiles that use connectors list
  `connector_tools` and `connector_call`; the coordinator has both.
- Names taken: `connector_tools`, `connector_call`; Google/Amazon/Shopify/portal tool names live *inside* their
  connectors (the planned registry names `gmail_read` / `gmail_draft` are not needed).
- The Python login check (`login_check/pipeline.py`) sends its results to `PUT /api/edots/connectors/portal-status`
  (best effort); the Rust login check should do the same when it takes over.
