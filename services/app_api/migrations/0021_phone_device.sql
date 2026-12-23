-- One phone, one entry (23 Dec 2026). A phone made a new entry each time its app was installed again or its Agent mode was
-- turned on, because nothing said which device it was. The app now sends an id it makes from the device, the same after a
-- new install: its entry is used again, with what the administrator decided about it. The id works like a password for
-- that entry, so only its SHA-256 is kept (worker/guard.js deviceOf); `code` is the short name people see for the phone.
ALTER TABLE sms_phone ADD COLUMN device_hash TEXT;
ALTER TABLE sms_phone ADD COLUMN code TEXT NOT NULL DEFAULT '';
ALTER TABLE sms_phone ADD COLUMN model TEXT NOT NULL DEFAULT '';        -- maker and model, as the phone says them
CREATE UNIQUE INDEX sms_phone_device ON sms_phone(device_hash) WHERE device_hash IS NOT NULL;

ALTER TABLE phone_agent ADD COLUMN device_hash TEXT;
ALTER TABLE phone_agent ADD COLUMN code TEXT NOT NULL DEFAULT '';
CREATE UNIQUE INDEX phone_agent_device ON phone_agent(device_hash) WHERE device_hash IS NOT NULL;
