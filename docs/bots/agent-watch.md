# Agent watch — `python run.py agent-watch --run-id <id>`

**When**: as every bot workflow finishes (`agent-watch.yml`, `workflow_run`); the inventory push
only when it did not succeed. By hand: run the workflow with a run id. The same workflow's
`schedule` job updates the work schedule (`docs/bots/work-schedule.md`).

* The GitHub watcher uses Cloudflare Workers AI through the authenticated Worker. It tries the configured tier first and can fall back between GPT-OSS 120B and 20B. Successful runs are scanned for error-level log entries and tracebacks. Failed runs retain the broader diagnostic search.

* A plainly fine run (succeeded, no more than twice its usual minutes, no ERROR / Traceback line in
  its log) is not sent to the model at all.
* Otherwise the model reads the run with read-only tools (`ultron.tools.runs`): the decrypted
  run.log (grep / tail), the files the run wrote (xlsx: rows, filled columns, counts per month or
  status), earlier runs of the workflow. The bot's own doc in this folder is its background.
* Answer STATUS: OK = nothing is sent, except for a failed run: a failure is always told (a plain alert with its
  error lines when the model called it fine), so text the model read can never silence one. STATUS: ALERT = a short English Telegram message: what
  happened, the cause, what it affected, the suggested next step, with the run's link.
* Model unreachable (free allocation used up for the day, model down), or its answer garbled (its own
  tool-call markup such as `<|channel|>` instead of a message, 2 Nov 2026): a plain alert with the
  run's ERROR lines instead.
* A cancelled run with no ERROR line is not reported (a newer run of the same workflow replaced it in
  the queue, or it was stopped by hand).
* **Auto-retry** (1 Nov 2026): a failed **first** attempt of a workflow in `[watch] retry`
  (`agent.toml`) whose ERROR lines match `[watch] retry_when` (read / connect timeout, connection
  reset or aborted, 502 / 503 / 504 including `HTTP 502` as the Drive errors write it, DNS
  failure, Google rate limit) is run again once (failed
  jobs only, `rerun-failed-jobs`; `agent-watch.yml` has `actions: write` for it). Telegram gets a
  short 🔁 message; the second attempt is watched as usual and never retried. Not retried:
  `ajio-spf` (raises tickets), `inv-push` (runs again in 3 hours), `myntra-otp` (time-bound), any
  cancelled run, and any other cause (session expired, password, wrong data).
* Otherwise it changes nothing: code fixes are proposed by `ci-fix.yml` ("Agent - AI fix on failure (opens a PR)": Claude Code, else Gemini CLI on the free `GEMINI_API_KEY`; SPF runs only).
* The agent is `ultron/` (the same for every seller); this seller's setup is `agent.toml`
  (company, channels, actions, tools). Setup for another seller: `ultron/README.md`.
* Memory (`ultron.core.memory`, in the dashboard worker's KV): before judging a run it reads the
  notes about that bot (known harmless issues the owner taught the agent, earlier incidents), and it
  notes every alert it sends, so a recurring problem is called recurring.

An alert also goes to the owner's WhatsApp when `CALLMEBOT_PHONE` / `CALLMEBOT_APIKEY` are set: only the bot's name and "Details on Telegram", no log lines (`integrations/whatsapp.py`).

A grep of a run's log keeps its **end** when it is too long for the model: the fatal lines are the last ones, and the retry check and the plain alert read that text too. `curl: (n)` counts as a passing cause.

A `[watch] lost_runner` workflow (`myntra-zero-td.yml`) whose self-hosted runner goes away mid-run is started once more with `runner=cloud`: the style lookups then go through the ULTRON app's Agent mode. Only workflows with no other inputs belong on the list: a dispatch starts them with defaults.
