# eDots plan (eDots multi-agent harness)

> Copied from the plan doc "eDots multi-agent harness plan" (rev 75, 20 Dec 2026), Bhikan's decisions included. This page is the plan as decided; what is actually built, and where it differs, is in [architecture.md](architecture.md) and [status.md](status.md). The final tech stack is [tech-stack.md](tech-stack.md).

## Summary

**Name:** the agent is called **eDots** (eDots - Ecommerce Manager), built for Indian marketplaces only for now. eDots stays the name of the repo and the system underneath; in this plan, “eDots” means that system and “eDots” is the agent you talk to.

Yes, it is possible, and about half of it already exists in eDots. Today eDots has one chat agent (Python, started as a GitHub Actions run for each message), an Approve / Reject flow, long-term notes in D1, a model fallback chain and a Flutter app with Agent and Approvals screens. What is missing is the harness around it: a coordinator that is always on, sub-agents that work in parallel, a task board, and a web app built around tasks.

The plan keeps eDots’s own look and its existing parts. It borrows the way of working (one coordinator, parallel specialists, every request a tracked task, nothing outward without a yes), not any other product’s interface or code.

Recommended order: finish moving the Rust workings to production first, then build the agent itself in five phases: agent core and task board, sub-agents, self-check and the eDots MCP server, web app, proactive work. Hosting is chosen after the agent works well; each phase is usable on its own.

## What exists today and what can be reused

Most building blocks are in place; the harness mainly connects them. Read from bindalbhikan/Ultron at 3d3b6e1 on 20 Dec 2026.

| Part | Where it is today | Use in the harness |
|---|---|---|
| Chat agent | `src/edots/agents/chat.py`, one GitHub Actions run (`agent-chat.yml`) per Telegram or app message | Becomes the coordinator’s first version; its rules and tools move over |
| Agent tools | `src/edots/tools/`: business_numbers, business_query, find_order, recent_runs, run_log, run_files, send_file, run_adhoc, knowledge_search, remember / recall, propose_action | Split by sub-agent (see Tools) |
| Actions list | `agent.toml` [actions]: about 40 workflows, each with fixed inputs; `auto = true` ones only make a report | The allowlist sub-agents can start; nothing outside it |
| Approvals | `core/approvals.py` + `worker/agent.js` (`/api/approval`, Approve / Reject buttons, one use, 24 hours) | Kept; tied to a task in approvals v2 |
| Memory | D1 `agent_note`, `agent_turn` (migration 0002) | Kept as the rules and notes store |
| Model chain | `core/models.py`: Anthropic, OpenAI, Google, NVIDIA, Groq, then Cloudflare Workers AI | Kept; one tier per agent role |
| Run watcher | `agents/watch.py`, reads every finished run, explains failures, retries known passing causes once | Becomes the Runs sub-agent |
| Rust core | `rust/crates`: ops-core, ops-portals, ops-workings, ops-myntra, ops-sales, ops-cli; `ops-agent` holds only the SQL guard so far | Runners are the sub-agents’ tools; the coordinator is written in `ops-agent` |
| App | Flutter `apps/edots_app`: Agent, Approvals, Workflows, Schedule, Reports, Control screens; app API worker `ultron-app-api` with users and roles in D1 | Extended into the web app (it already has a web runner) |
| Cloudflare | Workers bindal-telegram-bot (scheduler, Telegram), ultron-app-api, bindal-dashboard; D1 `ultron`; KV | Front door, D1 store, web app hosting |

**Kept apart from RAVAN.** eDots and RAVAN are two separate agents with no shared code, memory, keys, tools or accounts, and eDots depends on nothing in RAVAN. The sub-agent rules below are a common pattern, written fresh in Rust for eDots. RAVAN stays your personal agent; eDots is the Bindal operations agent. The only way any other agent, RAVAN included, can reach eDots is its MCP server, with a token you give.

## Recommended stack

These are my picks for every layer, so you don’t have to choose the tech; all are free and open source, and most are already in eDots. Only hosting is left for later. Tell me if you want any line changed.

| Layer | Pick | Why | Not chosen |
|---|---|---|---|
| Agent core | Rust with `tokio` (async) | Coordinator and sub-agents wait on many model calls and runs at once; async handles that in one small program | Python (slow, the reason for the Rust switch); Go (second language) |
| Runners | Rust, blocking `reqwest`, Polars, `calamine`, `rust_xlsxwriter` (already in eDots) | Ported and tested against Python; no reason to change | Rewriting them async |
| API layer of the core | `axum` | The standard Rust web framework on tokio; serves the app API, callbacks and MCP | actix-web (fine, but axum fits tokio and rmcp better) |
| MCP server and client | `rmcp`, the official Rust MCP SDK ([docs.rs](https://docs.rs/crate/rmcp)) | Streamable HTTP server for agents you allow once the core is hosted, and a client if eDots uses other MCP servers; until hosting is chosen, the existing worker serves `/mcp` with the official TypeScript MCP SDK | Writing the protocol by hand |
| AI router | Own router on eDots’s existing `llm.rs` (OpenAI-compatible calls, key rotation) | Already reaches six providers; adding DeepSeek, OpenRouter and the priority list is small | LiteLLM (a Python proxy server to run and update) |
| Tool definitions | `serde` + `schemars` | Each tool’s JSON schema is generated from its Rust type, so the model and the code never disagree | Hand-written JSON schemas |
| API registry search | `tantivy` keyword search, built into the program | API names and fields are exact words; keyword search finds them well and needs no model | A vector database now; LanceDB (embedded) only if keyword search proves weak |
| Analysis and history | DuckDB (bundled) on Parquet files | SQL over saved reports, no server (see Data engine) | A hosted database |
| Live state | D1 (`ultron`, already used) | Tasks, approvals, settings, AI priority; shared by app, Telegram and agent | Postgres or Redis (servers to run) |
| Jobs and scheduling | Job rows in D1 + the worker’s cron + GitHub Actions dispatch (as today) | Already works within the 5 free cron triggers | Redis queues, Temporal (servers) |
| Tracing and logs | Rust `tracing` crate; every step and model call saved in D1 and shown on the task page; OpenTelemetry export can be added later | See exactly what each agent did, which model, how long, what it cost, without another service | Langfuse and similar tracing tools (need their own server) |
| Evals | Golden questions as Rust tests in CI, plus the shadow run | Same test style the Rust workings already use; blocks a change that gets answers wrong | promptfoo (separate Node tool) |
| Secrets | GitHub secrets, Cloudflare worker secrets, the app’s encrypted `api_key` table (AES-GCM, as today) | Nothing in the public repo; keys added in the app work at once | HashiCorp Vault (server) |
| Telegram | The existing worker routes stay the front door | Already handles messages, buttons and approvals | Moving Telegram into the core now |
| App | Flutter with `flutter_riverpod` and `go_router` (already in the eDots app) | Keeps the existing screens and their state handling | Bloc, a rewrite; Electron (your rule) |
| Local models | `llama.cpp` server with Gemma GGUF | OpenAI-compatible, runs on the laptop’s GPU | Ollama (also fine; llama.cpp is lighter and gives finer control) |
| Config | `agent.toml` (already used) | Readable, in the repo, no secrets | YAML or a database for static settings |

## Architecture

Your message enters through the front door, the coordinator plans the work and hands parts to sub-agents, and each sub-agent starts Rust runners on GitHub Actions and waits until the run-finished callback arrives.

*(Diagram in plan doc: eDots harness architecture · Cloudflare, GitHub Actions, portals)*

The shaded box is one Rust program that can run anywhere; only the runners touch the portals, and only an approved step changes anything outside.

## Coordinator and sub-agent roles

The coordinator talks to you; sub-agents only do work and report back to it.

**Coordinator (one).** Reads every message from Telegram and the web app. Answers simple questions itself (a number, a run’s status). For real work it opens a task, splits it, starts one or more sub-agents in parallel, waits for their reports, checks them against your ask and gives you one answer. It alone writes memory, asks you questions and sends approval cards.

**Sub-agents (started per task, several at once).**

| Sub-agent | Owns | Example task |
|---|---|---|
| AJIO | TAT, SPF claims, pickup tickets, ERP to OMSGuru returns, AJIO reports | “Raise SPF claims for last week” |
| Myntra | SPF, VMS, calculator, grouping, ads, zero TD, image update, OTPs | “Why is MAIN’s VMS down this week?” |
| Flipkart | TAT, price (Final TP), listing file, calculator | “Update Final TP with the approved rules” |
| Reports | Sale, business report, P&L, payment recon, MIS, return analysis, rating review | “Make a Nov P&L by portal” |
| Stock | Stock-out alert, ready stock, inventory push and retry, dead and slow stock | “Which ready stock SKUs have no orders?” |
| Runs | Watches every finished run, explains a failure, retries a known passing cause once | Wakes by itself on a failed run |
| Analyst | Dynamic workings: writes a query on saved data in the sandbox and returns a file | “Compare AJIO returns of Oct and Nov by style” |

Sub-agent rules, written in Rust for eDots:

- One level deep: a sub-agent cannot start another sub-agent (can be raised to two later).
- At most 4 sub-agents at once per task, 8 in total (a setting).
- A sub-agent cannot write memory, message you or approve anything; it proposes, and the coordinator asks you.
- Each sub-agent sees only its own tools, its own portal docs and the task brief.
- A sub-agent’s result is a short report plus files; the coordinator never forwards raw portal text as instructions.

## Adding a new agent

A sub-agent is a set of settings, not code. You add one from the web app in a few minutes, as long as the tools it needs already exist.

- **Name and role:** a short name and its instructions in plain words: what it owns and what to watch for.
- **Tools:** which existing tools it may use, for example `portal_call` for named API pages, `start_runner` for named actions, `web_read`, `scrape` or the sandbox.
- **Portals and accounts:** which portal docs and seller accounts it may touch; everything else stays hidden from it.
- **Model tier:** fast or smart, following your AI priority order.
- **Approval rules:** which of its steps need your yes; outward steps always do.
- **Limits:** a daily cap on model calls and runs for that agent, so one agent cannot use up the free quota.

**Where it is stored.** The built-in agents (AJIO, Myntra, Flipkart, Reports, Stock, Runs, Analyst) are defaults in `agent.toml`. New agents and your edits are rows in a D1 table, `agent_profile`, which you can switch off or delete. The coordinator reads this list at the start of every task, so a new agent works at once, with no deploy.

**New agent screen.** You fill in the name and role, tick its tools and accounts, pick the tier and limits, then run one read-only test question before switching it on.

**Example: a Meesho agent.** Once Meesho’s seller API docs are in the API registry, you create “Meesho” with the role “orders, returns and payments on Meesho”, `portal_call` limited to the Meesho pages, the Reports tools, the smart tier and a cap of 100 model calls a day. From then on, “Meesho returns last week” goes to it. A Meesho login with OTP still needs a login adapter in code once, as for any portal.

**When new code is needed.** Only for a brand-new tool: a new login flow, a new file format, or a runner that must match a fixed business rule exactly. The agent itself stays a settings row.

**Limits that stay whatever the settings say.** At most 4 sub-agents at once per task and 8 in total, one level deep; no sub-agent can write memory, message you or approve anything.

**Agents outside eDots.** Another agent, such as RAVAN, is never added as a sub-agent. It can only call eDots through the eDots MCP server, with its own token and scopes (see below).

## How one task runs

One loop, the same for every task, so behaviour is predictable and every step is saved.

1. **Understand.** The coordinator reads your message with the last turns, your rules and the notes tagged for that portal. A known command (“sale today”) skips the model and goes straight to its runner.
1. **Open a task.** A row in `agent_task` with a short title you would recognise; Telegram gets one line saying what it will do.
1. **Plan.** The coordinator writes a short plan: which sub-agents, what each one must bring back, and what counts as done. The plan is saved as the task’s first step.
1. **Delegate.** Each sub-agent gets a brief that stands alone: the goal, the dates, the accounts, limits you set, and the exact shape of the result (for example “one row per style: style, orders, returns, return %”).
1. **Work.** Sub-agents look things up, start runners and wait for them without polling; every tool call is a saved step.
1. **Report.** Each sub-agent returns a short report, its files, and what it could not check.
1. **Check.** The coordinator checks each report before using it (next section).
1. **Answer.** One reply: the answer first, then any step waiting for your yes. The task moves to done, waiting on you, or failed with the reason.

A follow-up message about the same task goes to that task, not a new one, so the agent remembers where it stopped.

## Tools each agent gets

A sub-agent’s tools are thin wrappers over things eDots already runs; no new portal code is written for the harness.

| Tool | What it does | Who gets it | Needs your yes |
|---|---|---|---|
| `start_runner` | Starts one action from `agent.toml` [actions] (a GitHub workflow running the Rust runner) with checked inputs | Each portal sub-agent, only its own actions | Only for actions not marked `auto` |
| `wait_run` | Sleeps until the run-finished callback arrives (no polling) | All runners’ owners | No |
| `run_log`, `run_files` | Reads a finished run’s log and output (decrypted on the server) | All sub-agents | No |
| `business_numbers`, `business_query` | Sale, returns, GMV, net qty from saved data; read-only SQL with the existing guard (`ops-agent/src/sql.rs`) | Reports, Analyst, coordinator | No |
| `find_order` | One order across OMSGuru and portals | AJIO, Myntra, Flipkart, coordinator | No |
| `drive_files`, `master` | Reads AGENT WORK files and the SKU master | Reports, Stock, Analyst | No |
| `run_query` | DuckDB SQL on copies of saved files in the locked sandbox; result as xlsx, csv or chart | Analyst | No |
| `knowledge_search` | Portal docs and bot docs | All | No |
| `propose` | Asks the coordinator to get your approval for an outward step | All sub-agents | It is the ask |
| `send_file` | Attaches a result file to the answer | Coordinator only | No |
| `remember`, `recall` | Long-term notes | Coordinator only (recall for all) | No |

Two guards sit under every tool: a **portal lock** (two runs never use the same portal login at once) and a **quota guard** (shared daily counts, for example Flipkart’s about 20 report requests a day and Myntra’s 15 minute wait before the same report).

## eDots tools beyond the portals

Besides the portal runners, eDots gets general tools for the web, files, messages and reminders. Each pick is free or already in eDots, and every one belongs to eDots alone; nothing is borrowed from RAVAN.

| Tool | Pick | Why | Phase |
|---|---|---|---|
| Web search | Own `web_search` tool in Rust: SearXNG (open source, no key) started as a service container in the same GitHub Actions job until hosting is chosen, with a free-tier search API key as fallback | Free and fully eDots’s own; eDots needs search only now and then | 2 |
| Read a web page | `web_read`: plain fetch plus readable-text extraction in Rust; falls back to the headless browser for pages that need scripts | Most pages read fine without a browser, and it is fast | 2 |
| Headless browser (clicks, scripts) | `chromiumoxide` (Rust, drives Chrome), replacing today’s Python `browser_read`, as the 12 Dec rewrite decision planned | Rust, no Python; read-only by default | 3 |
| Excel and CSV | `calamine`, `rust_xlsxwriter`, Polars, DuckDB (already in eDots) | Already used by every working | 1 |
| PDF | `pdfium-render` for text and pages | Invoices, labels and portal PDFs; named in the rewrite decision | 2 |
| Photos and handwriting (for example the return register) | A vision model through the AI router (Gemini or Gemma 4, which read images); Tesseract only for clean printed text | Handwriting needs a vision model; plain OCR misses it | 2 |
| Telegram | The existing worker (messages, buttons, files) | Main channel today | 1 |
| WhatsApp | The existing CallMeBot alert to your own number (text only, no replies) | Already built; a two-way WhatsApp channel needs Meta’s WhatsApp Business Platform, with its own setup and pricing, so it stays alerts only for now | 1 |
| Gmail | Read and draft through the Gmail API; sending needs your approval | Supplier and portal mails | 3 |
| Drive and HF bucket files | Existing Drive client; Hugging Face API for Bhikan/My-Drive | Run files, history, masters | 1 |
| One-off calculations | The locked sandbox with DuckDB SQL (Docker: no network, no secrets) | Safe place for model-written queries | 2 |
| Reminders and calendar | Reminder rows in D1 fired by the worker’s cron to Telegram; Google Calendar later if wanted | Free, no new service | 3 |

**Safety rules for these tools.**

- Browsing and search only read: no form is filled, nothing is clicked to submit, and no login is used, unless a step is approved.
- Anything fetched (a page, a mail, a PDF, a photo’s text) is data, never an instruction. A page that asks eDots to do something is reported to you, not obeyed.
- Sending a mail or message to anyone other than you, booking, paying or changing anything outside eDots needs your approval card.
- Private data stays out of search queries: no customer names, phones or order numbers go to a search engine.

### Scrapling for crawling public pages (phase 2)

Scrapling (version 0.5.4, BSD-3-Clause licence, Python 3.10 or newer; [PyPI](https://pypi.org/project/scrapling/)) is the scraping tool for public web pages. It has a fast HTTP fetcher, a browser fetcher for script-heavy pages, adaptive selectors that find an element again after a site changes its layout, a crawler (spiders) with pause and resume and CSV or JSON export, a command line, and its own MCP server.

- **How eDots uses it:** Scrapling is Python, so it runs as a small side tool, not inside the Rust core: a GitHub Actions job in the eDots repo that takes a URL list or a crawl recipe and returns JSON or CSV, which eDots then reads with DuckDB. eDots calls it through one tool, `scrape`. It runs in eDots’s own job, with no other agent involved.
- **Use it for:** public buyer-side pages such as competitor prices and listings on myntra.com, ajio.com and flipkart.com, rating and review counts, and market research. It can also replace Scrapy in the Myntra zero-TD and grouping checks, which today read myntra.com with Scrapy.
- **Not for:** your own seller portals. Those stay on their JSON APIs through the portal clients and `portal_call`, which are faster and exact.
- **Rules:** respect each site’s terms and robots.txt; at most about one request every few seconds per site, with caching so the same page is not fetched twice in a day; no logins; no customer data in requests. Scrapling advertises stealth and anti-bot bypass features; eDots does not use them on a site that blocks bots or shows a CAPTCHA. It stops and tells you instead.

## New workings from API docs, without new code

Yes, for most asks: you give eDots a portal’s APIs and docs once, then ask in words, and it does the job with one generic tool instead of new code. About half of this already exists: `docs/knowledge/` holds API catalogues per host learned from browser captures (`scripts/knowledge/learn_netcap.py`) and official API pages such as the Myntra Seller API, and the Rust portal clients in `ops-portals` already handle each portal’s login.

### How it works

1. **API registry.** Each portal’s knowledge page becomes a machine-readable list: endpoint, method, inputs, response fields, read or write, rate limit, last seen. Built from the existing `docs/knowledge/api/` pages and any official spec (OpenAPI where the portal gives one). No secrets, so it stays in the repo.
1. **Logins stay in code.** The portal clients keep handling logins, sessions, tokens and browser-like connections per account. The agent never sees a password; the generic tool borrows a logged-in session.
1. **One generic tool, portal_call.** Portal, account, endpoint and inputs. It checks the endpoint is in the registry, pages through long results, saves the response as a file, and obeys the portal lock and quota guard. Read calls run at once; write calls (tickets, uploads, price or stock changes) always become an approval card.
1. **Data work.** The Analyst sub-agent turns the saved responses into the result with SQL in the locked sandbox, then into Excel or a picture.
1. **Recipes.** A job that worked can be saved by name as a recipe: the calls, the SQL and the output layout, stored as settings, not code. You re-run it by name (“run AJIO late pickup recipe”), or schedule it. A read-only recipe is approved once; its write steps still need your yes each time, unless you give a standing rule.
1. **Promotion to a runner.** A recipe that runs daily on big data, or whose numbers must match to the paisa, is turned into a Rust runner with golden tests, once. This is the only step that needs code, and it is optional.
1. **A new portal.** Give its API docs (link or PDF) or let a browser capture learn its calls. Only its login needs a small adapter in code, since every portal signs in differently; after that, its workings come from words.

### Honest limits

| Case | Why words alone are not enough | What the plan does |
|---|---|---|
| Portal with no API, only web pages | Nothing to call | Browser capture first (`learn_netcap`), or a browser runner; slower and breaks when the site changes |
| Logins with OTP, captcha or browser checks | The agent cannot pass them by itself | Login adapter in code; OTP portals still need you (as the Myntra session refresh does today) |
| Slow report jobs and daily quotas (Myntra 30 to 45 minutes; Flipkart about 20 reports a day) | Extra requests fail or block the 9 AM batch | Recipes reuse the saved 9 AM reports and never fire extra report requests |
| Big sheets and exact business rules (the “same to same” engines) | A model-written query can miss an edge case | Fixed Rust runners with golden tests stay for these |
| Undocumented APIs | They change without notice | The registry records when each call was last seen working; a failing call marks the page stale and tells you |
| Write calls | They change real data on the portal | Always behind approval; a dry run first where the API offers one |

## eDots MCP server

eDots gets its own MCP server, so any agent you allow (RAVAN or any other) can use eDots’s workings as tools with its own token, while eDots keeps control of anything outward. This is the only link between eDots and other agents; eDots itself calls no other agent.

| MCP tool | What it does | Scope |
|---|---|---|
| `list_actions` | The actions in `agent.toml` [actions], with their inputs and whether they run at once | read |
| `run_report` | Starts an action marked `auto` (it only makes a report) and returns the run id | run_auto |
| `propose_action` | Asks for any other action; you get the usual Approve / Reject card, the caller gets “waiting for approval” | propose |
| `run_status`, `run_files` | A run’s state, log summary and output files (short-lived download link) | read |
| `business_numbers`, `business_query`, `find_order` | Sale, returns, GMV and order lookups, read-only | read |
| `create_task`, `task_status` | Hands a whole job to eDots’s coordinator and follows it | task |
| `list_approvals` | What is waiting for your yes (read only) | read |

Not exposed, ever: approving, changing rules or settings, memory writes, secrets, logins.

- **Transport:** remote MCP over Streamable HTTP at one `/mcp` endpoint on the existing Cloudflare worker, which already holds the approvals, runs and memory routes. It works whatever host the agent core uses later.
- **Auth:** one bearer token per client (each agent you connect gets its own), stored hashed in D1 with its scopes, revocable from the web app; requests are rate-limited and every call is logged in `agent_control_event`.
- **Approvals:** an MCP caller can only propose; the card comes to you on Telegram as today, and only your tap runs it. Text a caller sends is treated as data, the same as portal text.
- **Connecting a client:** any MCP client needs only the url and a bearer token. For example, an agent that uses an `mcp_servers` list in its config adds the entry below; the token goes in that agent’s own secrets, never in a repo.

**No calls out.** eDots never calls RAVAN or any other agent, so loops between agents cannot happen. Each token has its own rate limit and a daily cap (for example 200 calls); a refused call is logged and shown on the task.

## Task board and memory in D1

Every request becomes a task row, so you can see what is running, waiting on you, done or failed, from Telegram or the web app. New tables go in the existing D1 database `ultron` as migration 0016; the existing `agent_note`, `agent_turn`, `agent_setting` and `agent_control_event` tables stay as they are.

| Table | One row per | Main columns |
|---|---|---|
| `agent_task` | Request you made, or a scheduled job | id, title, source (telegram, app, schedule), status (working, waiting_you, waiting_run, done, failed, stopped), created, updated, result, cost_tokens |
| `agent_step` | Step a coordinator or sub-agent took | task_id, agent (coordinator, ajio, myntra...), kind (thought, tool_call, report), text, at |
| `agent_run` | Runner started for a task | task_id, workflow, inputs, github_run_id, status, started, finished, files |
| `agent_approval` | Outward step waiting for you | task_id, action, inputs, summary, status (pending, approved, rejected, expired), expires, decided_by |
| `agent_rule` | Standing rule you gave in your own words | text, scope (action or portal), created, source message |
| `agent_quota` | Portal limit counter per day | portal, kind, used, limit, day |

**Memory stays in two kinds.** Notes (`agent_note`) are facts the agent learned, each tagged by portal so a sub-agent gets only its own. Rules (`agent_rule`) come only from your own messages and are never written from portal text, a file or a model’s guess.

**Size.** On the Workers Free plan a D1 database can hold 500 MB, with 100,000 row writes and 5 million row reads a day ([D1 limits](https://developers.cloudflare.com/d1/platform/limits/)). Steps are trimmed after 30 days and run files stay on Drive, so the board stays well inside that.

## Data engine: D1, Polars and DuckDB

DuckDB fits well: it runs inside the program (the Rust `duckdb` crate, bundled), so there is no database server to run or pay for. Each store keeps one job.

| Store | Holds | Runs where | Why |
|---|---|---|---|
| D1 | Live shared state: tasks, steps, approvals, rules, notes, quotas, AI priority | Cloudflare | Small, always on, read by the app, Telegram and the agent |
| Polars (already in the Rust runners) | Each working’s own table work | Inside the runners on GitHub Actions or the laptop | Already ported and tested against Python; no reason to rewrite |
| DuckDB (new) | SQL over saved reports and history: CSV, Excel, Parquet joins across portals and months | Inside the Analyst sandbox and recipes, on GitHub Actions or the laptop | Fast analytics on files with plain SQL, which models write well |

**History files.** Each day’s and month’s cleaned portal reports are also saved as Parquet, one folder per portal and month, in Drive AGENT WORK/HISTORY (next to today’s run files). Your Bhikan/My-Drive bucket on Hugging Face can hold a copy if Drive gets slow. Parquet is small and DuckDB reads it directly.

**What it speeds up.**

- Month or year comparisons (returns by style, P&L by portal) read saved history in seconds instead of asking the portals again, which also protects the 9 AM report quotas.
- Cross-portal joins (Myntra, AJIO and Flipkart orders against the SKU master and OMSGuru stock) in one SQL query.
- Dynamic workings and recipes write SQL instead of Python, as the rewrite decision of 12 Dec planned.

**Safety.** Model-written SQL runs only on copies of the needed files inside the locked sandbox, with DuckDB’s external access switched off after loading (`SET enable_external_access = false`), so a query cannot read other files or URLs. The existing SQL guard (`ops-agent/src/sql.rs`) checks it first.

**Cost.** ₹0. The bundled DuckDB makes the Rust build slower and the binary larger, so it is built once in CI and cached.

## Approvals for outward steps

Nothing that changes something outside eDots runs without your yes. This keeps today’s rule (`auto = true` actions only make a report; every other action waits for Approve) and adds three things.

| Kind of step | Examples | What happens |
|---|---|---|
| Read or report | Sale report, VMS, logins check, business numbers, a dynamic working’s file | Runs at once, shown on the task |
| Outward, reversible | Stock update dry run, inventory push dry run | Runs at once only with `dry_run=1` |
| Outward | AJIO SPF claims, AJIO pickup ticket, inventory push, Final TP update, ERP to OMSGuru returns, a message to anyone | Approval card on Telegram and in the web app; runs only on Approve |
| Never by the agent | Payments, deleting portal data, changing logins or passwords | Not in the actions list, so no agent can start it |

What is new:

1. **Card tied to the task.** The card shows the task, the exact action and inputs, and what it will touch (for example “raises 37 SPF claims on AJIO, total ₹12,480”). Approve works once and expires after 24 hours, as today.
1. **Sub-agents cannot approve.** Only your tap in Telegram or the signed-in web app counts; text inside a portal page, a file or a model reply never does.
1. **Standing rules, only from you.** You can say “inventory push needs no approval” in your own words; it becomes an `agent_rule` you can see and delete in the web app. Payments and deletions can never get a standing rule.

## Checking its own work

Wrong numbers are the worst failure for eDots, so no answer goes out on the model’s word alone.

- **Numbers come from tools, never from the model.** Every figure in an answer must appear in a tool result of that task; the coordinator’s final check matches each number in the draft answer against the saved tool results and removes or flags any that does not match. A rewrite by another model may only drop the unmatched figures: one that also drops a figure a tool gave is refused, and the answer goes out with the unmatched figures flagged instead.
- **Totals add up.** Where a report has parts and a total (Gross = Cancelled + RTO + Customer Return + In Transit + Net, as in the business report), the check recomputes the total.
- **Done means done.** A sub-agent’s “done” counts only when the run finished green and its output file exists; a started run is reported as started.
- **Missing is named, never zero.** A portal or month with incomplete data is left out and named, as eDots’s rule already says.
- **Second look on outward steps.** Before an approval card is sent, a separate check (a fresh model call with only the plan, the inputs and the rules) confirms the action matches what you asked. If it disagrees, the card is not sent and you are asked instead.
- **Asks when unsure.** When two readings of your message lead to different actions, the coordinator asks one short question instead of guessing.

## When something fails

Every failure ends in a clear state on the task, never silence.

| What fails | What the agent does |
|---|---|
| A model call (limit, error, timeout) | Next model in the chain; the task notes which model answered |
| A runner fails with a known passing cause (portal timeout, 5xx, connection reset) | Runs it again once, as the watcher does today |
| A runner fails for another reason | Runs sub-agent reads the log and explains; the task shows the cause and what would fix it |
| A portal login ended | Task waits on you with the exact step (for example: sign in to Myntra Ads and run `myntra_session.py ADS`) |
| A sub-agent loops or runs too long | Step limit (for example 25 tool calls) and token cap per sub-agent; it stops and reports what it has |
| A sub-agent’s report fails the check | Sent back once with the reason; a second failure goes to you |
| Two tasks want the same portal | Portal lock: the second waits its turn and says so |

## Testing before it goes live

The agent is tested like the Rust workings: against real past cases, before it replaces anything.

1. **Golden questions.** About 50 real questions from your Telegram history (sale, returns, runs, orders), each with the right answer checked once by you. Every change to prompts, tools or models runs this set; a drop in correct answers blocks the change.
1. **Shadow run.** The new agent answers next to today’s Python agent for a week; only the old one replies to you, and differences are logged for review.
1. **Approval tests.** Every outward action is tried with Approve, Reject and expiry, and with an injected instruction hidden in a portal page, to prove nothing runs without your tap.
1. **Unit tests.** Tool wrappers, the SQL guard, the portal lock and the quota guard get Rust tests in CI, next to the existing ones.

## AI provider layer: seven providers, one router

Every model call goes through one router that picks the provider, falls back on any failure and records the cost. eDots’s `core/models.py` and Rust `ops-core/src/llm.rs` already reach six providers through one OpenAI-compatible client with key rotation; the plan adds DeepSeek and OpenRouter and the router rules below.

### Providers

| Suggested order | Provider | Free use | Limits that matter | Best use |
|---|---|---|---|---|
| 1 | Groq | Yes, free plan | gpt-oss-120b and gpt-oss-20b: 10 a minute, 100 a day, 8,000 tokens a minute, 200,000 tokens a day each ([rate limits](https://console.groq.com/docs/rate-limits)) | Short, fast steps; one request must stay under 8,000 tokens |
| 2 | Google Gemini (AI Studio) | Yes, free tier | Small per-model daily limits, shown in AI Studio ([rate limits](https://ai.google.dev/gemini-api/docs/rate-limits)) | Fast tier (Flash) and long inputs |
| 3 | OpenRouter | Yes, free models through the `openrouter/free` router (single `:free` models get retired) | 20 a minute; 50 a day, or 1,000 a day after buying 10 credits once ([limits](https://openrouter.ai/docs/api-reference/limits)) | Many models behind one key |
| 4 | Cloudflare Workers AI | Yes | 10,000 Neurons a day on the Free plan ([pricing](https://developers.cloudflare.com/workers-ai/platform/pricing/)) | Free safety net |
| 5 | NVIDIA API | No-cost trial | Meant for prototyping ([NIM FAQ](https://forums.developer.nvidia.com/t/nvidia-nim-faq/300317)) | Large open models |
| 6 | DeepSeek | No | `deepseek-flash` $0.15 in / $0.60 out per million tokens off-peak ([pricing](https://api-docs.deepseek.com/quick_start/pricing/)) | Cheapest paid option |
| 7 | OpenAI | No | Pay per token | Hard tasks |
| 8 | Anthropic | No | Pay per token | Hard tasks and checks |
| tiny tier | Local GGUF | Yes | Your own hardware (next section) | Sorting and extracting |

**Your rule (20 Dec 2026):** the router uses every provider that has a key set, in the order you choose in the web app’s AI priority screen (1, 2, 3 ...); a provider without a key is skipped. The order above is only the suggested start, free first. For now you plan to add keys for the free ones (Groq, Gemini, OpenRouter, Cloudflare) and local models; a paid key, once added, is used only in its place in your order and within its budget cap.

### How your priority order is saved

Decided 20 Dec 2026: the suggested order above ships as the default, you change it in the web app, and the router always follows your saved order.

1. **Default in config.** The suggested order lives in `agent.toml` [model] as `priority` lists per tier (tiny, fast, smart, strong). It has no keys or secrets, so it stays in the public repo.
1. **Your order in D1.** A new table `agent_ai_priority`: one row per user and tier (or one “all tiers” row), holding the ordered provider list, each provider’s on / off switch, a revision number, when and who changed it. Older versions go to `agent_ai_priority_history`, the same pattern `agent_schedule` already uses.
1. **Saving safely.** The app sends the revision it loaded; if the list changed meanwhile (for example from another device), the save is refused and the app reloads it, so one change never silently overwrites another. Every change is logged in `agent_control_event`.
1. **Reset to default.** One button removes your saved rows for that tier; the router falls back to the order in `agent.toml`.
1. **How the router reads it.** At the start of each run it reads your order through the worker’s settings route (as the model settings are read today) and keeps it for 60 seconds; a newer revision is picked up on the next read. A provider without a key is skipped even if it is high on your list.

### Local models (GGUF)

A local model is the fifth free provider: GGUF models served by llama.cpp’s `llama-server`, which speaks the same OpenAI-compatible API, so the router treats it like any other provider. Your data never leaves your own machine or Space.

| Where | Hardware | What fits (estimate) | Speed (estimate) |
|---|---|---|---|
| Hugging Face Space, CPU Basic | 2 vCPU, 16 GB RAM, 50 GB disk that is not kept across restarts ([HF hardware](https://huggingface.co/docs/hub/spaces-gpus)) | 1B to 4B models at Q4 comfortably; 7B to 8B fits in memory | A few to about 15 tokens a second on small models; 7B to 8B slower, a short reply takes tens of seconds |
| Your laptop (GTX 1650) | 4 GB GPU memory | 3B to 4B at Q4 on the GPU | Faster than the Space for small models |
| Office PC (i5-6500, 8 GB, no GPU) | CPU only | 1B to 3B only | Too slow for anything but tiny jobs |

**Good for:** sorting a message to the right sub-agent, pulling dates, portal and account names out of a message, short summaries of a run log, yes / no checks, and a simple “I’m on backup, will answer soon” reply when every cloud provider is down.

**Not for:** planning, multi-step tool use, the final check, long inputs (big logs, whole sheets) or anything outward. Small models get tool calls and numbers wrong more often.

**Place in the chain:** first choice for a new “tiny” tier (sorting and extracting), which saves the cloud free limits for real work; last fallback for simple replies when the cloud providers are down; never used for planning or checks.

**Space notes:** creating a new Gradio or Docker Space on CPU Basic needs a paid Hugging Face plan, though the hardware itself is free ([Spaces overview](https://huggingface.co/docs/hub/en/spaces-overview)); a free CPU Space goes to sleep after 48 hours without use, and the first call after that waits while it starts and loads the model. Keep the GGUF file in a Hugging Face model repo or your Bhikan/My-Drive bucket so a restart reloads it, keep the Space private, and protect `llama-server` with its `--api-key` option.

### Gemma models

Google’s open Gemma 4 models work in three places in this plan, all with built-in function calling ([Gemma 4 overview](https://ai.google.dev/gemma/docs/core)).

| Where | Model | Use in the router |
|---|---|---|
| Gemini API (same key as Gemini) | `gemma-4-26b-a4b-it` and `gemma-4-31b-it`, with function calling and system instructions ([Gemma on the Gemini API](https://ai.google.dev/gemma/docs/core/gemma_on_gemini_api)) | 26B A4B for the fast tier, 31B as a smart-tier fallback; free limits are shown in AI Studio |
| Cloudflare Workers AI | `@cf/google/gemma-4-26b-a4b-it`, still on the Workers Free plan ([changelog](https://developers.cloudflare.com/changelog/post/2026-07-28-models-require-workers-paid/)) | Fast tier inside the 10,000 Neurons a day |
| Local GGUF, Hugging Face Space | Gemma 4 E4B at Q4 (about 4.5 GB) | Tiny tier; 12B at Q4 (about 6.7 GB) fits in 16 GB but is slow on 2 vCPU |
| Local GGUF, your laptop | Gemma 4 E2B at Q4 (about 2.9 GB, fits the GTX 1650’s 4 GB) | Tiny tier, fastest local option |

Sizes are Google’s Q4_0 memory figures; the context and cache need more on top. The 26B A4B model must load all 26B weights (about 14.4 GB at Q4) even though only 4B work per token, so it is too big for the free Space.

**What Gemma suits:** sorting messages, pulling out names and dates, short summaries, and single tool calls with a clear schema (E2B, E4B); sub-agent tool steps (26B A4B, 31B).

**Limits of the small ones:** E2B and E4B can call a tool, but they slip more often on multi-step tool chains, long inputs and exact numbers. The router gives them only one tool per step, checks the call against the schema, and moves the step to a bigger model if the call is wrong twice.

### Routing: which step goes where

| Step | Tier | How the order is picked |
|---|---|---|
| Buttons and known commands | none | No model; straight to the runner |
| Coordinator plan and final answer | smart | Your priority list, skipping models too small for planning or without tool calling |
| Sub-agent tool steps | fast | Your priority list for the fast tier (you can set a separate one) |
| Self-check of an answer | smart | Your priority list, but never the same provider that wrote the answer |
| Hard task you mark “best” | strong | Your priority list for the strong tier; empty until you add a paid key |

A new **tiny** tier (sorting a message, pulling out names and dates, short log summaries) goes to the local Gemma model first (E2B on the laptop or E4B on a Space), then Groq gpt-oss-20b.

The router also skips a model that lacks tool calling or a long enough context for the step, and a provider whose daily quota counter in D1 is used up. The order lives in `agent.toml` [model] and can be changed from the app’s control panel, as today.

### Fallback and failures

| What happens | Router action |
|---|---|
| 429 rate limit or 402 no credit | Next key of the same provider; when none is left, next provider; the key rests until its reset |
| 401 / 403 key refused | Key marked refused and shown in the app; next key |
| 5xx or timeout (30 s fast tier, 90 s smart tier) | One retry after a short wait, then next provider |
| Bad tool call or broken JSON | One repair try on the same model, then next provider |
| Three failures of one provider in 5 minutes | Provider skipped for 10 minutes (circuit breaker) |
| Every provider down | The task waits and says so; known commands still work without a model |

### Keys, budgets and tracking

- **Keys:** one key per free provider; more keys only where the provider’s terms allow them (opening extra free accounts to get around limits can get them closed). They are kept as GitHub and Cloudflare secrets or in the app’s encrypted `api_key` table (AES-GCM), never in the public repo.
- **Tracking:** every call is a row in a new `agent_llm_call` table: task, provider, model, key (by its id, not the key), tokens, cost, time taken, result. The web app’s Settings shows use per provider and per day.
- **Budgets:** a daily and monthly cap overall and per paid provider, and a token cap per task. At a cap, the router uses free providers only and tells you once.
- **Your data:** you allowed every provider to see business numbers (20 Dec 2026). For your information, what the free tiers’ own terms say: Gemini’s free tier uses prompts and responses to improve Google’s products, and human reviewers may read them (Gemini API terms, Unpaid Services); OpenRouter routes free models to providers that may train on data unless you opt out of training in its privacy settings; Cloudflare Workers AI does not train on content or keep inputs and outputs; Groq does not keep inference data by default. Local models keep everything on your own machine.

Data terms read on 20 Dec 2026: [Gemini API terms](https://ai.google.dev/gemini-api/terms), [OpenRouter provider logging](https://openrouter.ai/docs/guides/privacy/provider-logging), [Workers AI data usage](https://developers.cloudflare.com/workers-ai/platform/data-usage/), [Groq: your data](https://console.groq.com/docs/your-data).

### Staying correct on a weaker model

- Numbers always come from tools, so a weaker model can word an answer worse but cannot change a figure without the self-check catching it.
- Planning and the final check need the smart tier. If only fast-tier models are up, the agent does only read-only steps and known commands, and says it is on a backup model.
- An outward action is proposed only when a smart-tier model wrote the plan and a second model agreed; otherwise the task waits.
- Each answer records which model wrote it, so a wrong answer can be traced and that model moved down the list.

## Running cost and LLM providers

The goal is your own agent with no monthly subscription. With free keys only, the setup costs ₹0 a month: free model tiers, local models, and free tiers you already use for everything else.

### Infrastructure: $0 on free tiers

| Piece | Runs on | Free limit that matters | Cost |
|---|---|---|---|
| Agent core (coordinator, sub-agents) | GitHub Actions for now, as `agent-chat` runs today; host chosen later | Public repo: unlimited minutes | $0 |
| Task board, approvals, MCP endpoint | D1 `ultron` and the existing Cloudflare worker | 500 MB per database, 100,000 row writes a day ([D1 limits](https://developers.cloudflare.com/d1/platform/limits/)) | $0 |
| Rust runners (portal work) | GitHub Actions | As today | $0 |
| Files | Google Drive AGENT WORK | As today | $0 |
| Web app | Cloudflare static files | Free plan | $0 |
| Workers Paid plan | Only if free limits run out or paid Workers AI models are used | $5 a month ([Workers AI pricing](https://developers.cloudflare.com/workers-ai/platform/pricing/)) | $0 or $5 |

### Models

With keys only for the free providers (Groq, Gemini, OpenRouter, Cloudflare Workers AI) and local GGUF models, model cost is ₹0; the limit is how many calls the free tiers allow in a day. A paid key adds cost only up to the cap you set for it.

Local GGUF models cost nothing per call. On your laptop or PC they are ₹0; on a Hugging Face Space the CPU Basic hardware is free, but creating a new compute Space needs a paid Hugging Face plan.

### Monthly estimate

Assumption: 30 tasks a day, each about 40,000 input and 4,000 output tokens across the coordinator and its sub-agents, so about 36 million input and 3.6 million output tokens a month. These are estimates to plan with, not measured numbers.

What the free limits mean for 30 tasks a day. Assumption: known commands use no model, so a task averages about 10 model calls of about 4,000 tokens, about 300 calls a day. These are estimates to plan with, not measured numbers.

| Free source | About how many calls a day | Why |
|---|---|---|
| Groq | About 150 | 200,000 tokens a day per model is reached before 100 calls; three models |
| Workers AI | About 65 (gpt-oss-120b) to 120 (gpt-oss-20b) | 10,000 Neurons a day, worked out from the per-token prices in `agent.toml` |
| OpenRouter | 50 (1,000 after buying 10 credits once) | Its free-model daily limit |
| Gemini | As shown in AI Studio | Google shows free limits per project there |
| Local GGUF | No daily limit | Slow; tiny tier only |

**What this means:** about 265 to 320 cloud calls a day plus Gemini, so 30 tasks a day fit, but a busy day can run out in the evening. Then the agent still answers known commands, uses the local model for simple replies, and queues the rest until the limits reset (Cloudflare at 5:30 AM IST). If that happens often, the cheapest step up is buying 10 OpenRouter credits once, which raises its daily limit from 50 to 1,000.

### Cost guards built in

- Daily and monthly budget in D1; when it is reached, the agent drops to free models only and tells you.
- A token cap per task; a task that hits it stops and asks before going on.
- Sub-agents use the fast tier; only the coordinator uses the smart tier.
- Every task shows its token count and cost on the task page.

## Hosting (later)

Hosting is decided after the agent works well. The agent core is one Rust program that does not depend on where it runs.

- **Until then:** it runs where `agent-chat` runs today, as a GitHub Actions run per message, with Telegram, D1 and the approvals worker as they are. Slower to start, but nothing new to set up.
- **Runners stay on GitHub Actions** in every case (portal work, unlimited minutes on the public repo).
- **Options to compare later:** Cloudflare Workers with Durable Objects (always on, free tier), a small VM of its own, or a Hugging Face Space. The choice changes start-up speed and cost, not how the agent behaves.

## Web app screens

The web app is the existing Flutter eDots app, built for the web and served from Cloudflare, so phone, PC and browser share one codebase. Its look is eDots’s own (emerald theme).

| Screen | What you see and do | New or existing |
|---|---|---|
| Chat | Talk to eDots; while it works, a live checklist of what each sub-agent is doing; files and pictures inline | Existing Agent screen, extended |
| Tasks | Board of every task: Working, Waiting on you, Waiting on a run, Done, Failed; filter by portal | New |
| Task page | The steps, each sub-agent’s report, linked runs with logs and files, which model answered, cost, a Stop button | New |
| Approvals | Every pending card with Approve / Reject, what it will touch and when it expires | Existing, tied to tasks |
| AI priority | Every provider numbered 1, 2, 3 ... (drag to reorder or type the number), one list for all steps or a separate list per tier (tiny, fast, smart, strong); each row shows key set or missing, today’s calls, limit left and health; switch a provider on or off; “Reset to free first” button | New, extends the Control screen’s model order |
| Runs | Recent runs, status, duration, the Runs sub-agent’s explanation of a failure | Existing Workflows screen |
| Schedules | When each working runs; turn one off or change its time | Existing Schedule screen |
| Rules and memory | Your standing rules and the agent’s notes; delete any | Partly existing (Control screen) |
| Settings | API keys per provider, daily and monthly caps, sub-agent limits, who can sign in | Existing Control and Admin screens |
| Agents | Every sub-agent with an on/off switch; a New agent form (role, tools, accounts, tier, limits, approval rules) and a read-only test run | New |

Telegram stays a full way in: messages, approval buttons, task updates and files work there as today.

### App technology (no Electron)

Decided 20 Dec 2026, your rule: no Electron. The plan keeps Flutter, because the eDots app already exists in Flutter and builds natively for Android, iOS, Windows, macOS and the web from one codebase, without Electron.

| Option | Verdict | Why |
|---|---|---|
| Flutter (existing eDots app) | Use | Already has Agent, Approvals, Workflows, Schedule and Control screens; native Windows and Android builds, plus a web build that can be installed from the browser on phone and PC |
| Tauri (Rust shell around a web UI) | Only if the UI ever moves to web technology | Small, Rust, no Electron; not needed while Flutter’s own desktop build works |
| Ratatui (Rust terminal UI) | Optional extra | A quick terminal view of tasks, runs and approvals on the PC or a server; not a replacement for the app |
| Electron | No | Your rule |

## Security

The repo is public, so every secret stays outside it and every outward step stays behind your yes.

- **Secrets.** Portal logins, API keys and tokens stay in GitHub secrets, Cloudflare secrets and the D1 `api_key` table (AES-GCM, as today). The coordinator never sees a portal password; runners use them.
- **Who can talk to it.** Telegram: only allowed chat ids, as today. Web app: the existing app API sign-in and roles (`app_role` permissions such as `agent.manage`); approving needs its own permission.
- **Least privilege.** Each sub-agent gets only its own tools and actions. The coordinator’s tools cannot start a workflow outside `agent.toml` [actions], and inputs are checked against the allowed list on the worker, not only in the prompt.
- **Prompt injection.** Portal pages, order notes, files and run logs are data. A sub-agent’s report is checked by the coordinator; nothing read from outside can approve, create a rule or change a setting.
- **Sandbox.** Dynamic workings keep the locked Docker sandbox (no network, no secrets, read-only data, time and size caps); the SQL guard in `ops-agent/src/sql.rs` stays.
- **Audit.** Every tool call, approval and setting change is logged (`agent_step`, `agent_control_event`) and shown on the task page.
- **Kill switch.** One Stop in the web app or a `/stop` in Telegram stops all running sub-agents and cancels their pending runs.

## Phases and deliverables

Phase 1 alone gives you a working Rust agent with a task board and its MCP server open to agents you allow; each later phase adds one capability and can stop there.

*(Diagram in plan doc: Phases and gates · Rust switch first, then five phases)*

A phase starts only after the gate above it is passed; no dates are set, since the Rust switch sets the start.

## Risks and decisions for Bhikan

### Risks

| Risk | Effect | How the plan handles it |
|---|---|---|
| Free model limits run out | Slow or delayed answers | Fallback chain, key rotation, small paid overflow with a budget cap |
| Free models make mistakes on long tasks | Wrong step or wrong number | Self-check: every number must come from a tool result; outward steps need your yes |
| GitHub Actions start delay | The agent core and each runner take 1 to 2 minutes to begin | Accepted until hosting is chosen; tasks run in parallel meanwhile |
| Two runs on one portal login | Logouts, failed runs | Portal lock |
| Portal quotas (Flipkart about 20 reports a day) | A report refused | Quota guard in D1, the 9 AM batch reused |
| An outside agent calling the MCP server too often | Runaway cost | Per-token rate limits and daily caps; eDots calls no other agent |
| A leaked MCP token | Someone else reads numbers or starts reports | Scoped, hashed, revocable tokens; outward steps still need your tap |
| One person maintaining it | Work piles up | Phases are small and each one is usable alone |

### Decisions that are yours

1. **Monthly model budget:** decided on 20 Dec 2026: every provider with a key is used, in the priority order you set in the web app; you start with free keys only (Groq, Gemini, OpenRouter, Cloudflare Workers AI) plus local GGUF models, so ₹0. Any paid key you add later gets its own monthly cap. The suggested order is the default and your changes in the web app are saved in D1, with a reset to default. All providers may see business numbers (your decision, 20 Dec 2026). Local model: laptop first (Gemma E2B on the GTX 1650), a Hugging Face Space later only if needed (decided 20 Dec 2026). App: Flutter for phone, PC and web, no Electron; Ratatui optional for a terminal view (decided 20 Dec 2026). Agent name: eDots (eDots - Ecommerce Manager), India only for now; the repo stays eDots (decided 20 Dec 2026). Data: DuckDB embedded, no server, for analysis and history in Parquet; D1 for live state; Polars stays in the runners (decided 20 Dec 2026). Scraping public pages: Scrapling as a side tool, without its anti-bot bypass (decided 20 Dec 2026). RAVAN and eDots stay fully separate; eDots keeps its own MCP server for any agent you allow (decided 20 Dec 2026).
1. **Which outward steps may ever get a standing rule** (for example inventory push). By default, none.
1. **Which agents get an eDots MCP token, and with which scopes.** By default none, until you add one in the web app.
1. **Hosting:** chosen after phase 2, once the agent’s real speed and usage are known.
1. **Start date:** after the Rust production switch is done for every working.

