-- eDots connectors (docs/edots/connectors.md): the owner's other apps eDots reaches (Google, GitHub, Hugging Face,
-- any MCP server, Amazon SP-API, Shopify) and the session portals Ultron already signs in to (Myntra, AJIO,
-- Flipkart; Meesho and Nykaa shown as coming). The Telegram worker (worker/connectors.js, binding AGENT_DB) is the
-- only one that reads or writes the secret columns: they hold AES-GCM ciphertext (key from the worker secret
-- CONNECTORS_SECRET, else KEYS_SECRET) and are never sent to the app. 0017 stays free for the core thread.
-- Times are unix seconds; JSON values are kept as TEXT.

-- one connector per account or store (google, google_2, amazon, myntra_dbcc, shopify_2 ...)
CREATE TABLE edots_connector (
  id TEXT PRIMARY KEY NOT NULL CHECK (length(id) BETWEEN 2 AND 32),
  kind TEXT NOT NULL CHECK (kind IN ('google', 'github', 'huggingface', 'custom', 'amazon', 'shopify', 'myntra', 'ajio',
                                     'flipkart', 'meesho', 'nykaa')),
  name TEXT NOT NULL DEFAULT '' CHECK (length(name) <= 120),
  url TEXT NOT NULL DEFAULT '' CHECK (length(url) <= 2048),
  auth TEXT NOT NULL DEFAULT 'none' CHECK (auth IN ('none', 'token', 'oauth', 'session')),
  header TEXT NOT NULL DEFAULT 'Authorization' CHECK (length(header) BETWEEN 1 AND 64),
  account TEXT NOT NULL DEFAULT '' CHECK (length(account) <= 200),   -- email, login, store or seller account shown
  config TEXT NOT NULL DEFAULT '{}',          -- not secret: Google services, Shopify shop, portal account, Amazon seller id
  tools TEXT NOT NULL DEFAULT '{}',           -- {tool: "on" | "ask" | "off"}
  tool_cache TEXT NOT NULL DEFAULT '[]',      -- the last tool list the agent read
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
  status TEXT NOT NULL DEFAULT 'needs_auth' CHECK (status IN ('needs_auth', 'connected', 'ended', 'error', 'coming')),
  last_error TEXT NOT NULL DEFAULT '' CHECK (length(last_error) <= 2000),
  checked INTEGER,                            -- last login check (session portals)
  secret_iv TEXT,                             -- encrypted JSON {token?, refresh_token?, client_id?, client_secret?, ...}
  secret_ct TEXT,
  access_iv TEXT,                             -- cached access token, encrypted
  access_ct TEXT,
  access_expires INTEGER,
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1)
);
CREATE INDEX edots_connector_kind ON edots_connector(kind, id);

-- a connector tool call that waits for the owner's Approve (the card carries only its id); kept 30 days
CREATE TABLE edots_connector_call (
  id TEXT PRIMARY KEY NOT NULL CHECK (length(id) = 16),
  connector TEXT NOT NULL,
  tool TEXT NOT NULL CHECK (length(tool) BETWEEN 1 AND 128),
  args TEXT NOT NULL DEFAULT '{}' CHECK (length(args) <= 60000),
  summary TEXT NOT NULL DEFAULT '' CHECK (length(summary) <= 600),
  task_id TEXT NOT NULL DEFAULT '',
  chat TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL CHECK (status IN ('pending', 'running', 'done', 'failed')),
  result TEXT NOT NULL DEFAULT '' CHECK (length(result) <= 8000),
  created INTEGER NOT NULL,
  updated INTEGER NOT NULL
);
CREATE INDEX edots_connector_call_created ON edots_connector_call(created);
CREATE INDEX edots_connector_call_connector ON edots_connector_call(connector, created);

-- one sign-in in progress: used once by GET /oauth/callback, gone after 10 minutes
CREATE TABLE edots_oauth_state (
  state TEXT PRIMARY KEY NOT NULL,
  connector TEXT NOT NULL,
  flow TEXT NOT NULL CHECK (flow IN ('google', 'mcp', 'amazon', 'shopify')),
  data_iv TEXT NOT NULL,                      -- encrypted JSON: PKCE verifier, token endpoint, client, resource, shop
  data_ct TEXT NOT NULL,
  expires INTEGER NOT NULL
);
CREATE INDEX edots_oauth_state_expires ON edots_oauth_state(expires);
