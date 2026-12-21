# eDots tech stack (final, 20 Dec 2026)

eDots ("eDots - Ecommerce Manager") is the Bindal operations agent built on eDots. It is fully separate from
RAVAN: no shared code, memory, keys, tools or accounts. Another agent can reach eDots only through the eDots MCP
server, with a token the owner gives.

Every pick is free and open source. Where a pick is behind a Cargo feature, the default build stays small and fast;
CI builds every feature.

| Layer | Pick | Why |
|---|---|---|
| Core | Rust (edition 2024, toolchain 1.97 as `rust/`), `tokio` | The coordinator and its 7 sub-agents wait on many model calls and runs at once; async handles that in one small program |
| API server | `axum` | The standard web framework on tokio; serves the app API and the MCP endpoint |
| MCP | `rmcp` (official Rust MCP SDK), eDots' own server, bearer token per client with scopes | Other agents use eDots' workings as tools; outward steps still wait for the owner |
| AI router | Own router on `reqwest` (OpenAI-compatible chat completions) | One client for every provider; default order OpenRouter, Cloudflare Workers AI, Groq, NVIDIA, Gemini last (owner, 21 Dec 2026); the owner's order from the app is saved in D1 |
| Local AI | `llama.cpp` (`llama-server`) with a Gemma GGUF on the laptop | Same OpenAI-compatible API; the router treats it as one more provider (tiny tier) |
| Tool schemas | `serde` + `schemars` | Each tool's JSON schema comes from its Rust type, so the model and the code never disagree |
| Portal APIs | eDots' portal JSON APIs, the browser-like TLS client of `rust/crates/ops-core/src/wire.rs` (in the runners), API registry + recipes | Logins stay in code; one generic `portal_call` tool reads the registry |
| Docs search | `tantivy` (feature `docs`) | API names and fields are exact words; keyword search needs no model and no server |
| Web search | SearXNG (no key) or a free search API key | Own `web_search` tool, eDots' only |
| Browser | `chromiumoxide` (feature `browser`), read-only by default | Rust headless Chrome for pages that need scripts |
| Scraping | Scrapling (Python), a small separate GitHub Actions job (`edots-scrape.yml`) for public pages | No anti-bot bypass; stops on a CAPTCHA and tells the owner |
| Files | `calamine` (read), `rust_xlsxwriter` (write), `pdfium-render` (PDF, feature `pdf`), Gemini / Gemma vision through the router for photos | Same libraries as the Rust workings |
| Data | D1 `ultron` (live state), DuckDB + Parquet (history, feature `analyst`), Polars (reports, in the runners) | No database server to run |
| Jobs | GitHub Actions (runners, the agent until hosting is chosen) + Cloudflare cron | Already in use |
| Messages | Telegram (worker + Bot API), WhatsApp alerts (CallMeBot, to the owner only), Gmail (read and draft; sending waits for approval) | Telegram stays the main channel |
| Logs and tests | `tracing`; `cargo test` with golden files | Every step and model call is saved on the task |
| App | Flutter + `flutter_riverpod` + `go_router` (the existing eDots app) | No Electron |
| Secrets | GitHub secrets, Cloudflare worker secrets, the app's encrypted `api_key` table | Nothing in the public repo |

## Not chosen

| Instead of | Not chosen | Why |
|---|---|---|
| Rust | Python, Go | Python is the reason for the Rust switch; Go would be a second language |
| Own router | LiteLLM | A Python proxy server to run and update |
| D1 | Postgres, Redis | Servers to run and pay for |
| tantivy | A vector database | Keyword search finds exact API names well; LanceDB only if it proves weak |
| Tracing crate | Langfuse and similar | Need their own server |
| Flutter | Electron, a rewrite | Owner's rule; the app exists |
