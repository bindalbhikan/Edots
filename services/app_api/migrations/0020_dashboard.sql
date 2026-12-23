-- The dashboard (docs/apps/dashboard.md).

-- Answers the Telegram worker made from GitHub and KV, kept for seconds (worker/agent.js). In D1 and not in KV: the free
-- plan lists and writes KV 1,000 times a day, which one open dashboard would use up, and D1 shows a write at once.
CREATE TABLE agent_cache (
  key TEXT PRIMARY KEY NOT NULL,
  value TEXT NOT NULL,
  at INTEGER NOT NULL
);

-- A code change the owner asked for, in the owner's own words. They stay here and never reach GitHub: the repository is
-- public. run_id is the code-change.yml run that builds it; the pull request's branch is ai-change/<run_id>.
CREATE TABLE agent_change (
  id TEXT PRIMARY KEY NOT NULL,
  request TEXT NOT NULL,
  asked_by TEXT NOT NULL,
  asked_at INTEGER NOT NULL,
  run_id TEXT UNIQUE,
  note TEXT NOT NULL DEFAULT ''
);
CREATE INDEX agent_change_asked ON agent_change(asked_at);

-- The owner's own choice for one action of agent.toml: ask = 0 it may start without asking, 1 it asks first.
-- No row: what agent.toml says (auto).
CREATE TABLE agent_rule (
  action TEXT PRIMARY KEY NOT NULL,
  ask INTEGER NOT NULL CHECK(ask IN (0,1)),
  updated_at INTEGER NOT NULL,
  updated_by TEXT NOT NULL
);

-- The GitHub run answering a chat question, so the dashboard can show how far it is and stop it.
ALTER TABLE app_chat_job ADD COLUMN run_id TEXT;

-- OpenRouter keys can be added in the panel too. SQLite changes a CHECK only by building the table again (0006).
CREATE TABLE api_key_new (
  id TEXT PRIMARY KEY NOT NULL,
  provider TEXT NOT NULL CHECK (provider IN ('anthropic', 'openai', 'google', 'nvidia', 'groq', 'openrouter')),
  label TEXT NOT NULL DEFAULT '',
  iv TEXT NOT NULL,
  ciphertext TEXT NOT NULL,
  last4 TEXT NOT NULL,
  position INTEGER NOT NULL DEFAULT 0,
  status TEXT NOT NULL DEFAULT 'ok' CHECK (status IN ('ok', 'limit', 'bad')),
  resting_until INTEGER NOT NULL DEFAULT 0,
  last_error TEXT NOT NULL DEFAULT '',
  last_used INTEGER NOT NULL DEFAULT 0,
  created_by TEXT REFERENCES user(id) ON DELETE SET NULL,
  created_at INTEGER NOT NULL
);
INSERT INTO api_key_new(id,provider,label,iv,ciphertext,last4,position,status,resting_until,last_error,last_used,created_by,created_at)
  SELECT id,provider,label,iv,ciphertext,last4,position,status,resting_until,last_error,last_used,created_by,created_at FROM api_key;
DROP TABLE api_key;
ALTER TABLE api_key_new RENAME TO api_key;
CREATE INDEX api_key_provider ON api_key(provider, position, created_at);

-- The activity page reads the latest of these (the shared controls: runs, schedule, rules, code changes).
CREATE INDEX agent_control_event_created_idx ON agent_control_event(created_at DESC);
