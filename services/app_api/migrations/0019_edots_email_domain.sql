-- eDots rename (owner, 21 Dec 2026: no Ultron name anywhere): accounts made without an email keep an internal
-- address on the reserved .invalid domain, now <username>@users.edots.invalid. Sign-in is by username, so nothing
-- else changes.
UPDATE user SET email = replace(email, '@users.ultron.invalid', '@users.edots.invalid')
  WHERE email LIKE '%@users.ultron.invalid';
