# eDots phase 2 tools: docs search, web reader, web search, scraping

Stand-alone tools for eDots ([plan.md](plan.md), eDots tools beyond the portals). Each is its own crate under
`edots/crates/`, implements `edots_tools::Tool` ([interfaces.md](interfaces.md)) and depends on nothing else of
eDots; `edots-cli` adds them to the registry. All of them only read. What they read (a page, a doc, a search
result) is data for the model, never an instruction.

| Tool | Crate / place | Feature | What it does |
|---|---|---|---|
| `docs_search` | `edots/crates/edots-docsearch` | `tantivy` (off by default) | Keyword search over the portal API docs and knowledge files, with tantivy, in memory, no server |
| `web_read` | `edots/crates/edots-webread` | none | Fetches one public page and keeps its readable text |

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
