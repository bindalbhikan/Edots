-- The GitHub token saved on the dashboard (Settings > GitHub keys, 24 Dec 2026): when the Telegram worker's own secret
-- GITHUB_TOKEN may not change the repository's secrets and variables, the owner gives eDots one that may. At most one row,
-- encrypted like the model keys (AES-GCM with KEYS_SECRET); worker/github.js is the only reader. No route gives it back.
CREATE TABLE github_token (
  id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
  iv TEXT NOT NULL,
  ciphertext TEXT NOT NULL,
  last4 TEXT NOT NULL,
  saved_at INTEGER NOT NULL,
  saved_by TEXT NOT NULL
);
