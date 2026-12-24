# Agent chat — `python run.py agent-chat`

**When**: on a plain-text Telegram message from an allowed chat (`agent-chat.yml`, `workflow_dispatch`
started by the worker's `askAgent`; inputs `text`, `chat_id`, `reply_to`). Never on a schedule.
Also started by authenticated app chat with `app_request`: only a request id is passed to GitHub;
the question and plain-text reply stay in D1 `app_chat_job`, isolated by the signed-in user.
App chat uses the same model/fallback chain and private conversation history, with only read-only
run/order/business/knowledge tools. It has no owner action tools or shared-note writes, and never
sends the answer or failure to Telegram. The worker rechecks access when the agent claims its request.
Its run tools (`runs`, `send_file`, `run_adhoc`) never read a private run: `agent-chat.yml` (every user's
conversation) and `code-change.yml` (`PRIVATE_WORKFLOWS` in `tools/runs.py`, the one place a run is read).

* The owner writes to the Telegram bot in plain words; eDots (`src/edots/agents/chat.py`) reads what
  it needs with its tools (`[chat] tools` in `agent.toml`: run history and logs, OMSGuru, the Myntra
  login checks, public web pages) and answers in the same chat, at most about 10 lines, numbers exact.
* Run times reach the model in UTC and as `started_local` (the machine's zone, the workflows' `TZ`), so
  the owner is told their own time and "today" is their day (`integrations/github.py` `brief`; it gave UTC
  times as the owner's and missed two of three zero TD failures, 23 Nov 2026).
* Web pages: `browser_read` (`edots.tools.browser`) opens them in Patchright, the only browser eDots
  uses (`edots.core.browser`). Public internet only, new empty profile each time, no logins; it
  reads and never clicks, types or sends. A page with a CAPTCHA or bot check is named and left out,
  never solved. CI installs it through the setup action (`browser: "true"`); on a seller's machine:
  `pip install -e ".[browser]"`, then `patchright install chromium`. `BROWSER_HEADLESS=0` shows the
  window; `BROWSER_CHANNEL=chrome` uses the installed Chrome.
* The model: the best of every provider with a key (Anthropic, OpenAI, Google AI Studio, NVIDIA, Groq),
  Cloudflare Workers AI last as the free fallback; the next one answers when one fails
  (`docs/bots/agent-models.md`). The control panel or `AGENT_MODEL*` variables override `agent.toml`.
* A day's returns ("kal ka portal return"): `daily_returns` (`workings/agent_tools.py`), by portal and courier from the
  team's Daily OTP sheet with the sale report's own rules (`sale/returns.py`), up to 31 days; a missing count or an
  unknown portal is named. `business_numbers` only knows whole months up to the last business report.
* Business questions: `business_numbers` (sale, cancelled, RTO, returns, net qty / value, GMV, by portal / month /
  account / brand, any period: "Oct-26", "2026-10-01 to 2026-10-15", "last month") and `business_query` (one read-only
  SQL over the same facts: brand, category, design, top N ...). The facts are the business report's own order lines
  (Drive AGENT WORK/BUSINESS FACTS, refreshed with each report; `run.py business-report --facts-only` rebuilds only them),
  so the agent's numbers are the report's. `business_query` and `master_sheet_query` go through `core/sql.py`: one
  SELECT over their own table only; a table function (`read_csv('<path or URL>')` ...) or any other table is refused
  before Polars runs, so a query can never read a file or call a URL.
  A measure the report shows as `-` for an order month (facts column NOT KNOWN)
  is `-` in the answer and its months are named; a requested portal with no facts, or facts that do not reach the whole
  period, is named. Facts that could not be uploaded are named on the business report's Telegram message (a
  `--facts-only` run fails), so stale facts are never served without a word.
* A report-only action (`auto = true` in `agent.toml` and the worker's `AGENT_ACTIONS`: sale, VMS, morning, SLA, stock,
  evening, weekly, deadstock, listings, MIS, Myntra / Flipkart TAT, returns, return reconciliation, AJIO ads) starts at once with `run_now`
  (worker `POST /api/run`, which refuses any other). Anything that changes something outside is proposed with
  `propose_action`: the owner gets Approve / Reject buttons and only an Approve tap starts it, from
  the fixed list in `agent.toml [actions]` (the worker's `AGENT_ACTIONS` must list the same).
* Memory: notes and earlier incidents from the worker's D1 database (`[memory]` in `agent.toml`).
  A preference, known_issue or decision note is the owner's own words, copied from the owner's messages in the
  chat (`tools/memory.py`): text from a log, a portal page or a file can never become one. Facts stay free.
* Every message gets its own run (no concurrency group: GitHub cancels all but one pending run of a group, which
  dropped messages); the conversation is one D1 row per turn, so runs side by side lose nothing, but a follow-up
  sent before the earlier answer is out does not see it yet.
* Time: the tool steps of one answer get `[chat] max_seconds` (540 s); then the model answers from what it has
  (2.5 minutes more at most), or the answer says it ran out of time. `RUN_TIMEOUT: 14m` stops the run before the
  job's 20 minutes, so its log is still encrypted and kept.
* An empty answer from the model is asked for once more, in words and without tools (24 Dec 2026: "sale report chahiye"
  ended in "Sorry, I could not find an answer"). A report asked for by its name starts that working (`sale` with
  `snapshot=current` for the picture); it is never rebuilt from a run's raw files.
* Not checked by the watcher (`[watch] skip`).
* Locally: `edots-py serve` answers the same messages by Telegram long polling (`host/polling.py`).
