-- "SMS only" phones get a credential (12 Dec 2026): POST /api/sms took any random phone id, so anyone who knew
-- the worker's address could write rows here and push fake courier SMS into the sheet. A phone now registers
-- once (worker/agent.js POST /api/sms/register), gets a random token (only its SHA-256 is kept here) and its SMS
-- are refused until an administrator allows the phone in the control panel. The phones that already sent SMS
-- stay allowed: each takes its token the first time it registers with its own id.
ALTER TABLE sms_phone ADD COLUMN token_hash TEXT;
ALTER TABLE sms_phone ADD COLUMN approved INTEGER NOT NULL DEFAULT 0 CHECK (approved IN (0, 1));
UPDATE sms_phone SET approved = 1;
CREATE UNIQUE INDEX sms_phone_token ON sms_phone(token_hash) WHERE token_hash IS NOT NULL;

-- Requests per client address and time window (worker/guard.js `withinLimit`; better-auth keeps its own
-- rate_limit table), for the routes that take no account: SMS registration and sending. A row lives until
-- its window ends.
CREATE TABLE request_limit (
  key TEXT NOT NULL,                             -- what is counted, e.g. "sms:<address>"
  slot INTEGER NOT NULL,                         -- the window's number (unix ms / window length)
  count INTEGER NOT NULL,
  expires INTEGER NOT NULL,                      -- unix ms when the window ends
  PRIMARY KEY (key, slot)
);
CREATE INDEX request_limit_expires ON request_limit(expires);
