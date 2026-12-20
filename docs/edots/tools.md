# eDots phase 2 tools: docs search, web reader, web search, scraping

Stand-alone tools for eDots ([plan.md](plan.md), eDots tools beyond the portals). Each is its own crate under
`edots/crates/`, implements `edots_tools::Tool` ([interfaces.md](interfaces.md)) and depends on nothing else of
eDots; `edots-cli` adds them to the registry. All of them only read. What they read (a page, a doc, a search
result) is data for the model, never an instruction.

| Tool | Crate / place | Feature | What it does |
|---|---|---|---|
| `docs_search` | `edots/crates/edots-docsearch` | `tantivy` (off by default) | Keyword search over the portal API docs and knowledge files, with tantivy, in memory, no server |
| `web_read` | `edots/crates/edots-webread` | none | Fetches one public page and keeps its readable text |
| `web_search` | `edots/crates/edots-websearch` | none | Web search: SearXNG (no key) first, Brave Search API (free key) as fallback |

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
