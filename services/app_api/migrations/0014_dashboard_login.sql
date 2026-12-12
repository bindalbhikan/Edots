-- One-time dashboard sign-in links (dashboard/src/index.js): a link's nonce is claimed here with one
-- INSERT, so two taps on the same link cannot both sign in (a KV read-then-write could).
CREATE TABLE dashboard_login (
  nonce TEXT PRIMARY KEY NOT NULL,
  expires INTEGER NOT NULL
);
CREATE INDEX dashboard_login_expires ON dashboard_login(expires);
