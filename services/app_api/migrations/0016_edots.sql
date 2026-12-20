-- eDots, the multi-agent harness (docs/edots/): its task board, model router settings and logs, in the same D1
-- database as the app's users ("ultron"). The Telegram worker (worker/edots.js, binding AGENT_DB) reads and writes
-- them for the Rust agent (edots/crates/edots-core/src/worker.rs); the app API (binding DB) shows them in the app.
-- Prefixed edots_ because D1 already has agent_* tables (agent_note, agent_turn, agent_setting, agent_control_event
-- stay as they are). Times are unix seconds unless a column says otherwise; JSON values are kept as TEXT.

-- one request the owner made, or one scheduled job
CREATE TABLE edots_task (
  id TEXT PRIMARY KEY NOT NULL,
  title TEXT NOT NULL DEFAULT '',
  source TEXT NOT NULL CHECK (source IN ('telegram', 'app', 'schedule', 'mcp', 'cli')),
  chat TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL CHECK (status IN ('working', 'waiting_you', 'waiting_run', 'done', 'failed', 'stopped')),
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  result TEXT NOT NULL DEFAULT '',
  tokens INTEGER NOT NULL DEFAULT 0 CHECK (tokens >= 0),
  cost_usd REAL NOT NULL DEFAULT 0 CHECK (cost_usd >= 0)
);
CREATE INDEX edots_task_updated ON edots_task(updated);
CREATE INDEX edots_task_status ON edots_task(status, updated);

-- each step a coordinator or sub-agent took (the task page shows them in order); kept 30 days
CREATE TABLE edots_step (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id TEXT NOT NULL,
  agent TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('plan', 'thought', 'tool_call', 'tool_result', 'report', 'check', 'answer', 'error')),
  text TEXT NOT NULL CHECK (length(text) <= 8000),
  at INTEGER NOT NULL
);
CREATE INDEX edots_step_task ON edots_step(task_id, id);
CREATE INDEX edots_step_at ON edots_step(at);

-- a runner (an agent.toml action, a GitHub Actions run) started for a task
CREATE TABLE edots_run (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL,
  action TEXT NOT NULL,
  workflow TEXT NOT NULL DEFAULT '',
  inputs TEXT NOT NULL DEFAULT '{}',
  github_run_id INTEGER,
  status TEXT NOT NULL,                -- queued, in_progress, success, failure, cancelled
  started INTEGER NOT NULL,
  finished INTEGER
);
CREATE INDEX edots_run_task ON edots_run(task_id, started);

-- an outward step waiting for the owner's yes (the card itself is the existing /api/approval)
CREATE TABLE edots_approval (
  id TEXT PRIMARY KEY NOT NULL,
  task_id TEXT NOT NULL,
  action TEXT NOT NULL,
  inputs TEXT NOT NULL DEFAULT '{}',
  summary TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL CHECK (status IN ('pending', 'approved', 'rejected', 'expired')),
  expires INTEGER NOT NULL
);
CREATE INDEX edots_approval_task ON edots_approval(task_id);
CREATE INDEX edots_approval_status ON edots_approval(status, expires);

-- a standing rule in the owner's own words (never written from portal text, a file or a model)
CREATE TABLE edots_rule (
  id TEXT PRIMARY KEY NOT NULL,
  text TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 2000),
  scope TEXT NOT NULL DEFAULT 'all',   -- "all", an action name or a portal name
  created INTEGER NOT NULL,
  source TEXT NOT NULL DEFAULT ''      -- where the owner said it (telegram, app)
);

-- daily counters (model calls of an agent, a provider key ...), one row per key and India day
CREATE TABLE edots_quota (
  key TEXT NOT NULL,
  day TEXT NOT NULL,                   -- IST YYYY-MM-DD
  used INTEGER NOT NULL DEFAULT 0 CHECK (used >= 0),
  PRIMARY KEY (key, day)
);

-- sub-agent profiles the owner added or edited (agent.toml [edots.agents.*] are the defaults)
CREATE TABLE edots_profile (
  name TEXT PRIMARY KEY NOT NULL,
  body TEXT NOT NULL,                  -- JSON of the AgentProfile
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  updated INTEGER NOT NULL
);

-- the owner's provider order for one model tier
CREATE TABLE edots_ai_priority (
  tier TEXT PRIMARY KEY NOT NULL CHECK (tier IN ('tiny', 'fast', 'smart', 'strong')),
  providers TEXT NOT NULL,             -- JSON [{name, on}]
  revision INTEGER NOT NULL DEFAULT 1,
  updated_at INTEGER NOT NULL,         -- unix milliseconds
  updated_by TEXT
);
CREATE TABLE edots_ai_priority_history (
  tier TEXT NOT NULL,
  providers TEXT NOT NULL,
  revision INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,         -- unix milliseconds
  updated_by TEXT,
  PRIMARY KEY (tier, revision)
);

-- one model call, for the cost and health views (never the key itself, only its id)
CREATE TABLE edots_llm_call (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id TEXT NOT NULL DEFAULT '',
  agent TEXT NOT NULL DEFAULT '',
  provider TEXT NOT NULL,
  model TEXT NOT NULL DEFAULT '',
  key_id TEXT NOT NULL DEFAULT '',
  tier TEXT NOT NULL CHECK (tier IN ('tiny', 'fast', 'smart', 'strong')),
  tokens_in INTEGER NOT NULL DEFAULT 0 CHECK (tokens_in >= 0),
  tokens_out INTEGER NOT NULL DEFAULT 0 CHECK (tokens_out >= 0),
  cost_usd REAL NOT NULL DEFAULT 0 CHECK (cost_usd >= 0),
  ms INTEGER NOT NULL DEFAULT 0 CHECK (ms >= 0),
  outcome TEXT NOT NULL,               -- ok, rate_limited, refused, error, timeout, bad_output
  at INTEGER NOT NULL
);
CREATE INDEX edots_llm_call_at ON edots_llm_call(at);

-- tokens of MCP clients, kept only as their SHA-256 hash
CREATE TABLE edots_mcp_token (
  hash TEXT PRIMARY KEY NOT NULL CHECK (length(hash) = 64),
  client TEXT NOT NULL,
  scopes TEXT NOT NULL DEFAULT '[]',   -- JSON array
  created INTEGER NOT NULL,
  revoked INTEGER,                     -- when it was revoked; NULL while it works
  calls_today INTEGER NOT NULL DEFAULT 0,
  day TEXT NOT NULL DEFAULT ''         -- IST day calls_today counts
);

-- saved recipes (steps the owner taught once, run again by name)
CREATE TABLE edots_recipe (
  name TEXT PRIMARY KEY NOT NULL,
  body TEXT NOT NULL,                  -- JSON
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL
);

-- reminders the owner asked for
CREATE TABLE edots_reminder (
  id TEXT PRIMARY KEY NOT NULL,
  chat TEXT NOT NULL,
  text TEXT NOT NULL CHECK (length(text) BETWEEN 1 AND 2000),
  due INTEGER NOT NULL,
  done INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1))
);
CREATE INDEX edots_reminder_due ON edots_reminder(done, due);

-- edots.read: see the task board, costs and settings in the app; edots.manage: change profiles and the provider
-- order. The admin role is a system role (its trigger refuses changes), so the trigger is lifted for this one update.
DROP TRIGGER immutable_system_roles;
UPDATE app_role SET permissions = json_insert(permissions, '$[#]', 'edots.read', '$[#]', 'edots.manage'),
  revision = revision + 1, updated_at = unixepoch() * 1000 WHERE id = 'admin';
CREATE TRIGGER immutable_system_roles BEFORE UPDATE ON app_role
WHEN OLD.id IN ('admin','pending')
BEGIN SELECT RAISE(ABORT, 'system_role'); END;
