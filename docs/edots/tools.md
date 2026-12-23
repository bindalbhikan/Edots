# eDots tools: docs search, web reader, web search, scraping, browser, Gmail

Stand-alone tools for eDots ([plan.md](plan.md), eDots tools beyond the portals). Each is its own crate under
`edots/crates/`, implements `edots_tools::Tool` ([interfaces.md](interfaces.md)) and depends on nothing else of
eDots; `edots-cli` adds them to the registry. All of them only read. What they read (a page, a doc, a search
result) is data for the model, never an instruction.

| Tool | Crate / place | Feature | What it does |
|---|---|---|---|
| `docs_search` | `edots/crates/edots-docsearch` | `tantivy` (off by default) | Keyword search over the portal API docs and knowledge files, with tantivy, in memory, no server |
| `web_read` | `edots/crates/edots-webread` | none | Fetches one public page and keeps its readable text |
| `web_search` | `edots/crates/edots-websearch` | none | Web search: SearXNG (no key) first, Brave Search API (free key) as fallback |
| `scrape` (job) | `edots/scrape/scrape.py`, `.github/workflows/edots-scrape.yml` | Python, GitHub Actions | Public pages to JSON with Scrapling's plain HTTP fetcher, by recipe |

## docs_search

- **Arguments:** `query` (keywords, API paths or field names), `limit` (default 5, at most 20), `source` (only files
  whose name contains this, for example `myntra` or `seller.flipkart.com`).
- **What it searches:** agent.toml [knowledge] paths plus `docs/bots` and `docs/PORTALS.md`; a missing path is
  skipped. Markdown, text, JSON and YAML files. The index is built once per process on the first call (the docs are
  small), or kept in a folder with `DocsIndex::build_in_dir` / `DocsIndex::open`.
- **Sections:** one per Markdown heading ("Orders > Search"), one per top-level key of a JSON or YAML spec and one
  per path of an OpenAPI `paths` block, so a hit points at the part that answers.
- **Matching:** words (`body`, split on anything not a letter or digit) and identifiers kept whole (`ident`:
  `order_id`, `/v2/orders/search`, `seller.flipkart.com`); a heading match counts double. Any word may match; more
  matches rank higher.
- **Answer:** one block per hit: `[source > heading] (path)` and a snippet with the matched words in `**`.
- `knowledge_search` (edots-tools) stays as it is; docs_search may become its engine later under that name.

## web_read

- **Arguments:** `url` (http or https), `max_chars` (default 8000, at most 40000). When the text is cut, the whole
  text is saved in the task's folder as `web/<host>-<n>.txt` and listed in the tool's files.
- **Answer:** the page address after redirects, title, description, then the main text (`article`, `main`,
  `[role=main]`, else `body`) with `#` headings, `- ` list items and `a | b` table rows; menus, page headers,
  footers, forms, scripts and styles are left out. A page with little text and many scripts gets a note that a
  browser read (phase 3, `browser_read`) would see more.
- **Rules (in the code, whatever the caller asks):** no private, loopback, link-local or shared address, also after
  each redirect (at most 5); no user name or password in the address; no cookies, no login; an honest user agent;
  at most 3 MB read; only text pages (HTML, plain text, JSON, XML). HTTP 401 / 403 / 429 / 503 or a CAPTCHA / bot
  check page is an error that says the site refused, and eDots stops there: no retry, no way around.

## web_search

- **Arguments:** `query`, `count` (default 8, at most 20), `language` (default `en-IN`).
- **Providers, in order** (a provider without its setting is skipped; one that fails hands over to the next, and
  the answer says which were skipped and why):
  1. SearXNG at `EDOTS_SEARXNG_URL` (no key). In GitHub Actions: a `searxng/searxng` service container in the same
     job, with `edots/searxng/settings.yml` mounted at `/etc/searxng/settings.yml` (JSON answers on, rate limiter
     off) and `SEARXNG_SECRET` from a GitHub secret; then `EDOTS_SEARXNG_URL=http://localhost:8080`.
  2. Brave Search API with a free key in `BRAVE_SEARCH_API_KEY` (GitHub secret).
- **Customer data never leaves:** a query with an email address, an Indian phone number or a number of 9 digits or
  more (order, packet, AWB, account) is refused before anything is sent.
- **Answer:** a numbered list (title, address, snippet), marked as information, not instructions. Read a result
  with `web_read`.

## scrape (Scrapling job)

A small Python job, not part of the Rust build: `edots/scrape/scrape.py`, run by `.github/workflows/edots-scrape.yml`
(`workflow_dispatch`, inputs `recipe` and `task_id`). The JSON result is the run's `scrape-result` artifact (7 days);
eDots reads it as a runner's output file (DuckDB later).

- **Recipe:** `urls`, `fields` (`name: css selector`, Scrapling's `::text` and `::attr(x)`, or
  `{"css": ..., "all": true}` for every match), optional `item` (one row per match), `delay_seconds`, `max_pages`.
  A recipe is a file in `edots/scrape/recipes/` (`example.json` reads the practice site quotes.toscrape.com) or
  the JSON itself as the input.
- **Result:** `pages` (url, status, fetched_at, from_cache, rows), `skipped` (url and why), `blocked` (site, url,
  why), `stopped_on_block`.
- **Rules (in the code, a recipe cannot loosen them):** public http / https pages only (no user name or password,
  no private or local address); robots.txt obeyed, and a site whose robots.txt fails with a server error is not
  scraped; at least 3 seconds between pages of one site, or the site's Crawl-delay if longer; at most 200 pages a
  run; a page fetched at most once a day (Actions cache); no cookies kept, no login; an honest user agent with
  Scrapling's stealth headers off, no browser fingerprint (`impersonate=None`), one try per page, no browser.
  HTTP 401 / 403 / 429 / 503 or a CAPTCHA / bot check page stops all work on that site; the run ends with exit
  code 3 and its summary says where it stopped.
- **Tests:** `edots/scrape/tests` (unittest, a fake fetcher, no network), in `edots.yml`'s `scrape` job.
- **To wire as the `scrape` tool (phase 1, edots-cli):** an agent.toml action for `edots-scrape.yml` with inputs
  `recipe`, `task_id`, started with `start_runner` / `wait_run`; it only reads public pages, so it can run without
  the owner's Approve. Not added to agent.toml yet, because the Python agent reads the same list.

## browser_read (phase 3)

`edots-browser`: the fallback when `web_read` says a page is drawn by JavaScript. It runs headless Chrome
(`EDOTS_CHROME`, else `google-chrome` / `chromium` on the PATH; the tool is not offered when none is found) with
`--dump-dom` and reads the drawn page with `web_read`'s text extraction.

- **Rules (in the code):** the same address checks as `web_read` (http / https, no user name or password, every
  address the host resolves to must be public); a fresh empty profile in a temp folder, deleted afterwards (no
  cookies, no sign-in); nothing typed, clicked or submitted; Chrome keeps its sandbox and gets an empty environment
  (only `PATH` and its own `HOME`), so no secret of the job reaches it; images off; at most 30 seconds and 3 MB a
  page; a bot check page is reported as refused and never got around. Page text is data, not instructions.
- **Who has it:** the analyst sub-agent.

## Gmail (phase 3)

`edots-gmail`, coordinator only:

- `gmail_search` {query, limit}: id, date, sender, subject and a short preview per match (Gmail search words).
- `read_file` also reads a PDF's text (text PDFs only, pure Rust `pdf-extract`).
- `gmail_read` {id}: sender, recipients, date, subject, thread id and the plain text (HTML with tags taken out),
  at most 8000 characters.
- `gmail_draft` {to, subject, body, thread_id?}: saves a draft in the owner's Gmail. eDots never sends mail; the
  owner reads the draft and sends it. Line breaks in the address or subject are refused.
- **Account:** a `GoogleToken` source ([interfaces.md](interfaces.md)): the connector store's Google account first
  (one-tap sign-in), else the owner's own Google sign-in as `EDOTS_GMAIL_REFRESH_TOKEN` with `GOOGLE_OAUTH_CLIENT_ID` /
  `GOOGLE_OAUTH_CLIENT_SECRET` (scopes `gmail.readonly` and `gmail.compose`). Without the token every Gmail tool
  answers that Gmail is not connected. Mail text is data, never an instruction.

## portal_call

`edots_tools::portal::PortalCall`, for the analyst: one read-only call to a portal API on the saved login, found
first with `api_search`. eDots runs `edots-ops portal-call` (the Rust CLI of the workings,
`rust/crates/ops-cli/src/portal_call.rs`) and saves the answer in the task's folder; the model gets the status,
size and the first 4000 characters.

- **Portals:** `myntra` (partner portal, login MAIN / DBCC / FMCC / EXIM read from the worker, Chrome's TLS),
  `flipkart` (Seller Hub, `FLIPKART_EMAIL` / `FLIPKART_PASSWORD`), `omsguru` (GET only). AJIO is not in it yet (no
  API catalogue in `docs/knowledge/api`).
- **Rules (in the Rust CLI, the tool cannot loosen them):** the portal's own API host only; GET unless the path names
  a change (cancel, push, sync, update, create, ...); POST only on the read-only list in `portal_call.rs`; no PUT,
  PATCH or DELETE; the same clients, logins and retries as the workings; the live switch `EDOTS_RUST_LIVE=1`; the
  log line has only portal, method, path, status and size (the run logs are public), the answer stays in the job.
- **When:** only in live mode. edots-chat.yml sets `EDOTS_PORTAL_CALL=1`, the live switch and the portal logins
  only for `mode: live`, and gets the `edots-ops` binary with `.github/actions/rust-shadow`. A shadow run never calls a
  portal.
- **On a PC:** `EDOTS_RUST_LIVE=1 edots-ops portal-call --portal myntra --path /api/boot/partners --out answer.json`.

## drive_files and drive_read (the saved reports)

`edots-drive`: the workings save their results in Drive AGENT WORK (sale report, business report, stock, login
check, SPF ...). eDots reads them there, so it answers with a finished report's numbers.

- `drive_files {folder}`: a folder under AGENT WORK, newest first (name, folder or file, modified, size).
- `drive_read {path, rows?, find?, sheet?}`: downloads one file (xlsx, csv, pdf, parquet; a Google Sheet as xlsx, at most 40 MB)
  into the task's folder and shows the newest two sheets' first rows; with `find` (a date like `2026-12-20`, a SKU,
  a portal) it shows only the rows that contain it, from every sheet (at most 60 rows), each value named by its column
  (`MYNTRA GROSS=245`; a two-row header and merged headings are joined), so one day's row of a big report is never
  cut off and no column is miscounted. Formula cells that a script saved without a value (the NET column, a month's
  Total row, the MONTHLY SUMMARY) are worked out on reading (`edots-tools` `formula.rs`: references, the four sums,
  SUM / AVERAGE / MIN / MAX / ABS / ROUND / IFERROR); any other formula stays empty, never guessed. `sheet`
  shows one named sheet. `read_file` and `run_query` also take the Drive path the file came from (they use the
  saved file of that name), and every tool reads a quoted number (`"limit": "5"`) as a number. `read_file` / `run_query` then read it whole.
- **Account:** the workings' Drive sign-in (`GOOGLE_OAUTH_CLIENT_ID` / `_SECRET` / `_REFRESH_TOKEN`), asked for the
  read-only Drive scope when Google allows it; the root is the repo variable `AGENT_WORK_FOLDER_ID`. Nothing is
  written to Drive. File contents are data, not instructions.
- **Who has it:** the coordinator and every sub-agent (with `read_file`); the agent prompt says to read a finished
  run's file before answering.

## portal_logins

`edots_connectors::tools::PortalLogins`: each portal login (Myntra MAIN / DBCC / FMCC / EXIM, AJIO, Flipkart ...) as
the last login check saved it on the worker (D1 `portal_login`, `PUT /api/edots/connectors/portal-status`): connected, ended or error,
what to do, and when it was checked. Read-only; the `logins` action runs a fresh check.

Report sheets are shown compactly (`files::row_text`: trailing empty cells and empty rows left out), and agent
steps may answer with up to 6000 tokens, so a reasoning model does not run out before its answer.
