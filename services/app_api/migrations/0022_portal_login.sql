-- Every portal login the workings use (23 Dec 2026, docs/apps/portal-logins.md): how the last login check found it, and who
-- signed in to it last. "Connected" used to mean only that something was saved, so a login that had ended still read as fine.
-- Never a cookie or a password: those stay where the workings read them (KV of the Telegram worker, GitHub secrets).
CREATE TABLE portal_login (
  id TEXT PRIMARY KEY NOT NULL,                 -- myntra_dbcc, omsguru ... (worker/logins.js loginId)
  name TEXT NOT NULL,                           -- as the login check names it
  state TEXT NOT NULL CHECK (state IN ('ok','soon','ended','unsure','info')),
  detail TEXT NOT NULL DEFAULT '',
  todo TEXT NOT NULL DEFAULT '',
  seller TEXT NOT NULL DEFAULT '',              -- the seller's number at the portal: a sign-in as another seller is not saved here
  position INTEGER NOT NULL DEFAULT 0,          -- the login check's own order
  checked INTEGER NOT NULL DEFAULT 0,           -- milliseconds, 0 = never
  connected INTEGER NOT NULL DEFAULT 0,         -- when a person signed in last
  connected_by TEXT NOT NULL DEFAULT ''
);
