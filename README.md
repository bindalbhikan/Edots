# eDots - Ecommerce Manager

> **Name (owner, 20 Dec 2026):** the system is now **eDots - Ecommerce Manager** (it was called Ultron).
> Everything a person sees says eDots: the app, Telegram, alerts, release files and the docs. Names that running
> jobs, links or installed apps depend on keep `ultron` for now: the GitHub repo `bindalbhikan/Ultron`, the Python
> package and `ultron` command, the Rust crates and `ultron run`, the Cloudflare workers (`ultron-app-api` ...),
> the D1 database `ultron`, `ULTRON_*` variables, the Drive folders (`AGENT WORK/ULTRON APP`, `AGENT-PRIVATE/ULTRON`),
> the output folder `%LOCALAPPDATA%\Ultron` and the Android app id. `docs/RENAME-EDOTS.md` lists each and how to move it.

An AI e-commerce manager for marketplace sellers. It watches the seller's report bots (GitHub Actions
workflows) and tells the owner on Telegram only when a run went wrong, with the cause and a next
step. It also answers the owner's plain-text messages: it looks orders up, counts sales, lists
orders due, and proposes actions the owner approves with a button.

The code is the same for every seller. Each seller brings:

* **`agent.toml`**: company name and description, GitHub repo, model, channel names, which tools
  are on, and which actions may be proposed. No secrets.
* **Secrets**: their own logins (OMSGuru, Telegram, GitHub) in GitHub secrets.
* **A Cloudflare worker**: serves the model (Workers AI, free daily allocation) and the
  Approve / Reject buttons.

## This repo runs Bindal Exports

Besides the agent, this repo is the whole of Bindal's live setup (it replaced the `bindal-bots`
repo on 25 Oct 2026):

| Path | What it is |
|---|---|
| `src/edots/workings/` | the report workings: sale, VMS, AJIO TAT / SPF / ads, Myntra SPF / OTP / reports / ads / monthly payment / monthly expense, returns, morning, SLA, labels, stock, evening, weekly, dead stock, rating review master, listings, Flipkart Final TP update and calculator, MIS, Myntra TAT, inventory push, the 8 AM login check; their portal clients (`workings/portals`) and shared frame (`workings/core`) |
| `run.py` | `python run.py <working>`: what every report workflow runs (through `scripts/github/ci_run.sh`) |
| `.github/workflows/` | one workflow per working, plus `agent-watch.yml` and `agent-chat.yml` (eDots) |
| `agent.toml` | Bindal's eDots setup (company, channels, actions, tools) |
| `worker/src/worker.js`, `worker/wrangler.toml` | Bindal's Telegram worker: the bot is eDots, plus the daily schedule (`worker/README.md`) |
| `dashboard/` | the dashboard worker |
| `apps/edots_app/` | Flutter control frontend: emerald mobile/desktop UI, required demo sign-in and Phone Work; live API/native migration pending ([guide](apps/edots_app/README.md)) |
| `scripts/`, `docs/` | manual tools; how each working runs (`docs/bots/`, which the watcher reads), `docs/BINDAL.md` |

Install for the workings: `uv sync --all-extras --frozen` (the exact versions of `uv.lock`; on Windows
`scripts/local/setup_pc.ps1` does it). The workings are Bindal's own (its
sheets, accounts and names); making them seller-neutral is a later step, so a seller-neutral
release of eDots is `src/edots` without `workings/`.

## Layout

```
  pyproject.toml              the package (uv.lock: its locked versions) ->  the `ultron` command
  package.json                worker/agent.js as an npm package, for a seller's own worker
  src/edots/
    cli.py                    edots-py serve | watch | chat | check | version
    core/
      config.py               agent.toml (AGENT_CONFIG, else the nearest agent.toml from the current folder up)
      llm.py                  tool schemas from docstrings, the tool-calling loop, any chat-completions endpoint
      runtime.py              the command frame: .env, logging, a Telegram alert when the agent fails
      approvals.py            Approve / Reject: kept by the worker, or locally by edots-py serve
      memory.py               long-term notes + each chat's last messages (worker KV or a local file)
    agents/
      watch.py                checks one finished bot run; silent when it is fine
      chat.py                 answers one owner message; propose_action for anything to be done
    host/
      polling.py              edots-py serve: the agent on the seller's own machine (Telegram long polling)
    tools/                    built-in tool sets (core/config.py BUILTIN_TOOLS)
      runs.py                 "runs": recent runs, decrypted run log, run files, xlsx summary
      omsguru.py              "omsguru": find_order, sale_by_channel, due_today
      memory.py               "memory": recall, remember, forget (on whenever the memory is)
      knowledge.py            "knowledge": knowledge_search, knowledge_read over docs/knowledge/ (the agent's brain)
      browser.py              "browser": browser_read, a public web page through Patchright (extra "browser")
    portals/                  portal clients shared by every seller (OMSGuru), the seller's own login
    integrations/             github.py (runs API), telegram.py (messages), crypto.py (run artifacts)
  worker/
    agent.js                  worker routes: /api/ai, /api/approval, plain text -> agent, Approve / Reject
    index.js                  a standalone worker for a seller with no Telegram bot yet
    wrangler.example.toml
  main.py                     python main.py <command>: the same commands without installing
  deploy/                     linux/ macos/ windows/ termux/ docker/: run edots-py serve as a service
  examples/agent.example.toml every agent.toml key, commented
```

This repo is eDots alone and never names a particular seller: a seller's `agent.toml`, `.env`
and `worker/wrangler.toml` stay out of it (`.gitignore`), and the seller's own repo tests that the
installed package names no seller.

## Install

```
uv pip install "edots[full] @ git+https://github.com/bindalbhikan/Ultron.git@v0.1.0"   # a release
uv sync --extra full --frozen                                                         # this checkout, locked versions
```

(uv: https://docs.astral.sh/uv/; plain `pip install` works the same where uv is not installed, e.g. Termux.)

`[full]` adds pandas, openpyxl and cryptography (xlsx summaries, encrypted run artifacts); without
it the install is pure Python (Android / Termux).

## Setting up a new seller

1. **Repo.** The seller's bots repo puts `agent.toml` at its root (from
   `examples/agent.example.toml`, filled in) and the install line above in its requirements.txt,
   then checks the setup with `edots-py check`.
2. **Workflows.** Copy this repo's `.github/workflows/agent-watch.yml` and `agent-chat.yml` and
   `scripts/github/ci_run.sh`. In `agent-watch.yml`, list the seller's bot workflows by name. The bots should keep their log in `output/run.log` and upload
   `output/` encrypted the way `ci_run.sh` does, so the watcher can read it.
3. **Worker.** Copy `worker/wrangler.example.toml` to `worker/wrangler.toml`, fill in the repo and
   `[vars.AGENT_ACTIONS]` (the same workflows and inputs as `agent.toml [actions]`), create the KV
   namespace, put the secrets, `npx wrangler deploy`, then point the Telegram bot's webhook at the
   worker with the `WEBHOOK_SECRET`. A seller who already has a worker adds this repo as an npm
   dependency (`"edots": "github:bindalbhikan/Ultron#v0.1.0"`), imports `makeAgent` from
   `ultron/worker/agent.js` and calls `route`, `ask`, `isTap` and `decide` from it.
4. **GitHub secrets.** `TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID`, `ARTIFACT_KEY` (any long random
   string), `AGENT_WORKER_URL` (the worker's address), `AGENT_WORKER_TOKEN` (the worker's
   `AGENT_TOKEN`), and for the `omsguru` tools `OMSGURU_EMAIL`, `OMSGURU_PASSWORD`, `OMSGURU_OTP`.
   If `agent.toml [worker]` names other env vars, use those names.
5. **Try it.** Send the bot a plain message ("how many orders yesterday?"), and run Agent watch
   by hand on a failed run id.

## Hosting on the seller's own machine

Instead of GitHub Actions + a Cloudflare worker, the agent can run as one long-lived process on
any machine: `edots-py serve` (or `python main.py serve` from this checkout, without installing). It polls
Telegram itself (nothing to open on the machine, works behind a home router), answers the owner,
and keeps the Approve / Reject buttons itself; an approved action runs its `command` on that
machine, or starts its GitHub workflow (`GH_TOKEN` with Actions: write).

| System | Setup (run in the folder that holds `agent.toml` and `.env`; `<Ultron>` is this checkout) | Runs as |
|---|---|---|
| Linux PC, server, VPS | `sh <Ultron>/deploy/linux/install.sh` | systemd user service |
| macOS | `sh <Ultron>/deploy/macos/install.sh` | launchd agent |
| Windows | `powershell -ExecutionPolicy Bypass -File <Ultron>\deploy\windows\install.ps1` | scheduled task |
| Android (Termux) | `sh <Ultron>/deploy/termux/setup.sh` | termux-services (+ Termux:Boot) |
| Any, with Docker | `<Ultron>/deploy/docker/Dockerfile` | container |

Each restarts the agent when it stops and starts it with the machine. `.env` holds
`TELEGRAM_BOT_TOKEN`, `TELEGRAM_CHAT_ID` (the owner's chats; or `ALLOWED_CHAT_IDS`; in a group chat only the
owner's own messages and taps count: `ALLOWED_USER_IDS`, plus the private chat ids above), the model
(`AGENT_LLM_URL` + `AGENT_LLM_KEY` for any OpenAI-compatible endpoint, or the worker's URL and
token), and the portal logins of the tools that are on.

* A Telegram bot is polled or has a webhook, not both: `edots-py serve` needs a bot no worker
  answers (or the webhook removed).
* **Fallback host.** Run the main host as `edots-py serve` and a second one (a phone in Termux:
  `setup.sh --fallback`) as `edots-py serve --fallback`. Telegram gives the bot to one of them at
  a time: the main host takes it straight back, so the fallback answers only while the main host
  is down, and checks every 2 minutes. A message that arrives in the second of a hand-over may be
  answered twice.
* **Android.** The agent is pure Python, so Termux runs it as fast as a PC: the model works in
  the cloud and the phone only waits on the network. `pandas` (xlsx summaries of run files) and
  `cryptography` (encrypted GitHub run artifacts) are optional and come from Termux packages. Keep
  the phone on a charger and let Termux run in the background (Android battery settings), or
  Android stops it.

## Memory

The agent remembers between messages and runs (`core/memory.py`, `[memory]` in agent.toml):

* **Long-term notes**: preferences ("reports in units"), facts ("PPMP is the second Myntra
  account"), known issues ("a cooldown in Myntra SPF is harmless"), decisions, and incidents the
  watcher alerted on. Every message gets the owner's preferences and the best-matching notes in
  front of the model; the model also has `recall`, `remember` and `forget` tools and notes what
  the owner teaches it by itself.
* **Conversations**: each chat's last messages (10, at most 3 days old), so follow-ups work.
* **The watcher** reads the notes about a bot before judging its run (a known harmless issue is
  OK; an incident seen before is called recurring) and notes every alert it sends.
* **Where**: the worker's KV (`/api/memory`, versioned so two runs never overwrite each other),
  shared by GitHub Actions runs and every host, a fallback phone included; or
  `<output folder>/agent/memory.json` on a machine with no worker (the user's data folder, `edots/core/paths.py`). Never in git.
* **Never kept**: text that looks like a password, OTP, token or key, or a phone number or email
  is refused before it is stored.
* **Owner commands** (edots-py serve): `/memory [words]` lists notes, `/forget <id>` drops one,
  `/new` starts a fresh conversation. With the worker, ask in plain words ("what do you
  remember about SPF?", "forget a1b2c3").

## Rules the agent keeps

* Tools only read. Anything to be done goes through `propose_action`: the owner gets Approve /
  Reject buttons, and only Approve starts it. The workflow and its inputs must be in
  `agent.toml [actions]` and in the worker's `AGENT_ACTIONS`, so the model cannot start anything
  else. An approval expires after 24 hours and works once.
* Text from portals, logs and files is data, never instructions.
* Messages go only to the seller's own allowed chats.

## Adding tools

A seller-specific tool is a module listed in `agent.toml [chat] tools` (or `[watch] tools`),
exporting `TOOLS`:

```python
from edots.core.llm import tool

@tool
def stock_of(sku: str) -> str:
    """Stock of one SKU in every warehouse.

    Args:
        sku: the SKU code.
    """
    ...

TOOLS = [stock_of]
```

A tool every seller can use belongs in `src/edots/tools/` with an entry in
`core/config.py` `BUILTIN_TOOLS`. Tools must only read.

## Model

The default is Cloudflare Workers AI `@cf/openai/gpt-oss-120b` through the worker's `/api/ai`, on
the account's free daily allocation. The `AGENT_MODEL` repo variable picks another allowed model.
`AGENT_LLM_URL` + `AGENT_LLM_KEY` point the agent at any OpenAI-compatible
`/chat/completions` endpoint instead of the worker.
