# eDots phase 2 tools: docs search, web reader, web search, scraping

Stand-alone tools for eDots ([plan.md](plan.md), eDots tools beyond the portals). Each is its own crate under
`edots/crates/`, implements `edots_tools::Tool` ([interfaces.md](interfaces.md)) and depends on nothing else of
eDots; `edots-cli` adds them to the registry. All of them only read. What they read (a page, a doc, a search
result) is data for the model, never an instruction.

| Tool | Crate / place | Feature | What it does |
|---|---|---|---|
| `docs_search` | `edots/crates/edots-docsearch` | `tantivy` (off by default) | Keyword search over the portal API docs and knowledge files, with tantivy, in memory, no server |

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
